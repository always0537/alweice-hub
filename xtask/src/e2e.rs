//! `cargo xtask e2e [--workers N] [--all]`, when the changes affect it (`changes.rs`) or with
//! `--all`: `dist --debug` with the test hooks, then N cores (1 when not
//! given), one for each Playwright worker, then the Playwright tests in `web/e2e/` against them.
//! Each core `i` has a folder of its own, `w<i>/` in a temporary folder: its data folder with a
//! password of its own, a free port, a home folder and a PATH holding only a fake `claude`.
//! Never touches the default data folder or port, or this machine's agent CLIs.
//!
//! For the session tests each fake home also has `.claude-e2e`, an account folder that counts as
//! signed in (its `.credentials.json` holds `{}`, not a real credential), there is an empty
//! working folder `work/`, and the core reads every agent's sessions from the script file
//! `session-script.json` (`HUB_TEST_SESSION_SCRIPT`, starting as `{}`) and their quota from
//! `quota-script.json`. The core offers services to sign in to, at a port of
//! `127.0.0.1` where nothing listens (`HUB_TEST_SERVICES`): the test that signs in listens there
//! itself. Playwright gets the path of `cores.json` in `HUB_E2E_CORES`: an array
//! whose element `i` is for the worker with `parallelIndex` `i`, with the core's `url` and
//! `password`, and the paths of its `sessionScript` (the tests rewrite it), `quotaScript`,
//! `workDir` and `home` (a test takes the signed-in account's `.credentials.json` away to see the
//! agent as not signed in, then puts it back), its data folder `dataDir` (the remote-machine
//! test gives the core its own SSH key there), and `servicesPort`, the port of `Fake`.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::ci::{npm_program, status_ok};
use crate::dist::{self, WEB_DIR_NAME};
use crate::{changes, e2e_report, repo_root};

const URL_PREFIX: &str = "Alweice Hub is running at ";

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Core(Child);

impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The folder each run's temporary folder is made in: `<target>/e2e`.
fn e2e_root() -> PathBuf {
    dist::target_dir().join("e2e")
}

/// Playwright's JSON report (`web/playwright.config.ts` writes it): `target/e2e-report.json`
/// under the repo root, like vitest's report, whatever `CARGO_TARGET_DIR` says.
fn report_path() -> PathBuf {
    repo_root().join("target").join("e2e-report.json")
}

/// Git stops looking for a repo at [`e2e_root`]: the target folder is inside this repo's
/// checkout, and the tests' plain folders must not count as part of it.
const GIT_CEILING: &str = "GIT_CEILING_DIRECTORIES";

fn hub(data: &Path) -> Command {
    let mut cmd = Command::new(dist::exe_path(true));
    for name in [
        "HUB_PORT",
        "HUB_WEB_DIR",
        "HUB_TEST_HOME",
        "HUB_TEST_PATH",
        "HUB_TEST_SESSION_SCRIPT",
        "HUB_TEST_SERVICES",
    ] {
        cmd.env_remove(name);
    }
    cmd.env("HUB_DATA_DIR", data).env(GIT_CEILING, e2e_root());
    cmd
}

fn set_password(data: &Path, password: &str) -> bool {
    let child = hub(data)
        .args(["password", "set"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cannot run password set: {e}");
            return false;
        }
    };
    let input = format!("{password}\n{password}\n");
    let wrote = child
        .stdin
        .take()
        .is_some_and(|mut s| s.write_all(input.as_bytes()).is_ok());
    wrote && child.wait().is_ok_and(|s| s.success())
}

/// The folders and files `fake_machine` prepares.
struct FakeMachine {
    home: PathBuf,
    bin: PathBuf,
    /// The session script the core reads (`HUB_TEST_SESSION_SCRIPT`).
    script: PathBuf,
    /// The quota script the core reads instead of the agents' real quota
    /// (`HUB_TEST_QUOTA_SCRIPT`).
    quota_script: PathBuf,
    /// An empty folder the session tests use as their working folder.
    work: PathBuf,
    services: PathBuf,
}

/// A home folder with an empty `.claude` and a signed-in `.claude-e2e`, a folder holding only
/// a fake `claude` that prints a version, an empty working folder, an empty session script and
/// an empty quota script, and a service at `services_port`: the core sees these instead of this
/// machine's, so real CLIs, histories and accounts never show up, and no quota or service is read
/// over the network.
fn fake_machine(root: &Path, services_port: u16) -> std::io::Result<FakeMachine> {
    let home = root.join("home");
    let bin = root.join("bin");
    let work = root.join("work");
    let script = root.join("session-script.json");
    let quota_script = root.join("quota-script.json");
    let services = root.join("services.json");
    std::fs::create_dir_all(home.join(".claude"))?;
    std::fs::create_dir_all(home.join(".claude-e2e"))?;
    std::fs::write(home.join(".claude-e2e").join(".credentials.json"), "{}")?;
    std::fs::create_dir_all(&work)?;
    std::fs::write(&script, "{}")?;
    std::fs::write(&quota_script, "{}")?;
    let fake = serde_json::json!([{
        "id": "fake",
        "name": "Fake",
        "about": "A service of the tests",
        "signInHint": "On the sign-in page, choose only the workspace of the tests. The service refuses the sign-in when a_site_with_a_name_so_long_that_it_does_not_fit_on_a_phone_in_one_line is chosen too.",
        "url": format!("http://127.0.0.1:{services_port}/mcp"),
    }, {
        "id": "own-app",
        "name": "Own app",
        "about": "A service of the tests that needs an app of the user's own",
        "appHint": "In the settings of an_app_with_a_name_so_long_that_it_does_not_fit_on_a_phone_in_one_line: Credentials.",
        "url": format!("http://127.0.0.1:{services_port}/mcp"),
    }]);
    std::fs::write(&services, fake.to_string())?;
    std::fs::create_dir_all(&bin)?;
    if cfg!(windows) {
        std::fs::write(
            bin.join("claude.cmd"),
            "@echo off\r\necho 9.9.9 (Claude Code)\r\n",
        )?;
    } else {
        let path = bin.join("claude");
        std::fs::write(&path, "#!/bin/sh\necho '9.9.9 (Claude Code)'\n")?;
        make_executable(&path)?;
    }
    Ok(FakeMachine {
        home,
        bin,
        script,
        quota_script,
        work,
        services,
    })
}

#[cfg(unix)]
fn make_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Starts the core on a free port, with the fake machine's home folder, PATH, session script,
/// quota script and service, and uploads slowed down (through the test hooks), and returns it with
/// its address.
fn start_core(data: &Path, machine: &FakeMachine) -> Option<(Core, String)> {
    let web_dir = dist::profile_dir(true).join(WEB_DIR_NAME);
    let mut child = hub(data)
        .args(["serve", "--port", "0", "--web-dir"])
        .arg(&web_dir)
        .env("HUB_TEST_HOME", &machine.home)
        .env("HUB_TEST_PATH", &machine.bin)
        .env("HUB_TEST_SESSION_SCRIPT", &machine.script)
        .env("HUB_TEST_QUOTA_SCRIPT", &machine.quota_script)
        .env("HUB_TEST_SERVICES", &machine.services)
        // Uploads and pastes are the only things these two slow, so their progress can be seen
        // moving: uploads to 4 MiB/s, pastes by 40 ms an item.
        .env("HUB_TEST_UPLOAD_THROTTLE", "4194304")
        .env("HUB_TEST_JOB_ITEM_DELAY_MS", "40")
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| eprintln!("cannot start the core: {e}"))
        .ok()?;
    let stdout = child.stdout.take()?;
    let core = Core(child);
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            println!("core: {line}");
            let _ = tx.send(line);
        }
    });
    let first = rx
        .recv_timeout(Duration::from_secs(60))
        .map_err(|_| eprintln!("the core printed no address"))
        .ok()?;
    match first.strip_prefix(URL_PREFIX) {
        Some(url) => Some((core, url.trim_end_matches('/').to_string())),
        None => {
            eprintln!("unexpected first line from the core: {first}");
            None
        }
    }
}

/// The number of cores (and Playwright workers) the arguments after `e2e` ask for: none is 1,
/// `--workers <N>` is N when N is an integer of 1 or more. Anything else is `None`.
pub fn parse_args(args: &[String]) -> Option<usize> {
    match args {
        [] => Some(1),
        [flag, n] if flag == "--workers" && n.bytes().all(|b| b.is_ascii_digit()) => {
            n.parse().ok().filter(|&n| n >= 1)
        }
        _ => None,
    }
}

/// Starts `n` cores one after another with `start` (given the index). When one does not start,
/// says which, drops (stops) the ones already started, starts no more, and answers its index.
fn start_cores<C>(n: usize, mut start: impl FnMut(usize) -> Option<C>) -> Result<Vec<C>, usize> {
    let mut cores = Vec::with_capacity(n);
    for i in 0..n {
        match start(i) {
            Some(core) => cores.push(core),
            None => {
                eprintln!("core w{i} did not start");
                return Err(i);
            }
        }
    }
    Ok(cores)
}

/// What the tests of one Playwright worker need about its core.
struct CoreInfo {
    url: String,
    password: String,
    session_script: PathBuf,
    quota_script: PathBuf,
    work: PathBuf,
    home: PathBuf,
    data: PathBuf,
    services_port: u16,
}

/// `cores.json`: element `i` for the worker with `parallelIndex` `i`.
fn cores_json(cores: &[CoreInfo]) -> String {
    let path = |p: &Path| serde_json::Value::String(p.to_string_lossy().into_owned());
    let array: Vec<_> = cores
        .iter()
        .map(|c| {
            serde_json::json!({
                "url": c.url,
                "password": c.password,
                "sessionScript": path(&c.session_script),
                "quotaScript": path(&c.quota_script),
                "workDir": path(&c.work),
                "home": path(&c.home),
                "dataDir": path(&c.data),
                "servicesPort": c.services_port.to_string(),
            })
        })
        .collect();
    serde_json::to_string_pretty(&array).unwrap_or_default()
}

/// `n` free ports, taken until the listeners are dropped.
fn free_ports(n: usize) -> std::io::Result<(Vec<TcpListener>, Vec<u16>)> {
    let listeners = (0..n).map(|_| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)));
    let listeners = listeners.collect::<Result<Vec<_>, _>>()?;
    let ports = listeners.iter().map(|l| Ok(l.local_addr()?.port()));
    let ports = ports.collect::<std::io::Result<_>>()?;
    Ok((listeners, ports))
}

/// The data folder of core `i`'s folder `dir` set up with `password`, and its fake machine.
fn prepare_worker(i: usize, dir: &Path, password: &str, port: u16) -> Option<FakeMachine> {
    if !set_password(&dir.join("data"), password) {
        eprintln!("password set failed for w{i}");
        return None;
    }
    fake_machine(dir, port)
        .map_err(|e| eprintln!("cannot prepare the fake home and PATH of w{i}: {e}"))
        .ok()
}

fn e2e_not_affected_line(reasons: &str) -> String {
    format!("e2e: not affected ({reasons})")
}

/// `cargo xtask e2e` with `workers` cores, one for each Playwright worker; `all` is `--all`.
pub fn run(workers: usize, all: bool) -> bool {
    let selection = changes::read(&repo_root(), all);
    if !selection.e2e {
        println!("{}", e2e_not_affected_line(&selection.reasons));
        return true;
    }
    println!("{}", selection.reasons);
    if !dist::run(true, true) {
        return false;
    }
    let web = repo_root().join("web");
    println!("==> npx playwright install chromium");
    if !status_ok(
        Command::new(npm_program("npx"))
            .args(["playwright", "install", "chromium"])
            .current_dir(&web),
    ) {
        return false;
    }

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    // Under the build's target folder rather than the system temp folder: on GitHub's Windows
    // runners the system temp folder is on C:, which Defender's signature update keeps busy for
    // the first minutes of a job, and every database write of the core then waits on it; the
    // target folder is on D: with the build. The process id and the time keep two runs at once
    // apart.
    let root = e2e_root();
    let temp = TempDir(root.join(format!("alweice-e2e-{}-{stamp}", std::process::id())));
    let dirs: Vec<PathBuf> = (0..workers).map(|i| temp.0.join(format!("w{i}"))).collect();
    let passwords: Vec<String> = (0..workers)
        .map(|i| format!("e2e-{stamp:x}-w{i}"))
        .collect();

    // Held until every core has a port of its own, so that none gets one of these.
    let (held, ports) = match free_ports(workers) {
        Ok(ports) => ports,
        Err(e) => {
            eprintln!("cannot find ports for the services: {e}");
            return false;
        }
    };
    println!("==> password set, fake machines ({workers})");
    let mut machines = Vec::with_capacity(workers);
    for (i, dir) in dirs.iter().enumerate() {
        let Some(machine) = prepare_worker(i, dir, &passwords[i], ports[i]) else {
            return false;
        };
        machines.push(machine);
    }
    println!("==> serve ({workers})");
    let started = start_cores(workers, |i| start_core(&dirs[i].join("data"), &machines[i]));
    let Ok(cores) = started else {
        return false;
    };
    drop(held);
    let infos: Vec<CoreInfo> = cores
        .iter()
        .zip(machines)
        .zip(passwords)
        .zip(&dirs)
        .zip(ports)
        .map(|(((((_, url), machine), password), dir), port)| CoreInfo {
            url: url.clone(),
            password,
            session_script: machine.script,
            quota_script: machine.quota_script,
            work: machine.work,
            home: machine.home,
            data: dir.join("data"),
            services_port: port,
        })
        .collect();
    let cores_file = temp.0.join("cores.json");
    if let Err(e) = std::fs::write(&cores_file, cores_json(&infos)) {
        eprintln!("cannot write {}: {e}", cores_file.display());
        return false;
    }
    let urls: Vec<&str> = infos.iter().map(|c| c.url.as_str()).collect();
    println!("==> playwright test against {}", urls.join(", "));
    // A report left by an earlier run must not be read as this run's.
    let report = report_path();
    let _ = std::fs::remove_file(&report);
    let ok = status_ok(
        Command::new(npm_program("npx"))
            .args(["playwright", "test"])
            .env("HUB_E2E_CORES", &cores_file)
            .env(GIT_CEILING, &root)
            .current_dir(&web),
    );
    // The report, passed or not, before the cores stop; it never changes the result. The only
    // place the report's environment is read.
    let env = e2e_report::Env::read();
    let summary = e2e_report::summary_path();
    e2e_report::show(&report, ok, &env, summary.as_deref());
    drop(cores);
    drop(temp);
    if ok {
        println!("xtask e2e: passed");
    } else {
        eprintln!("xtask e2e: failed");
    }
    ok
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn workers_default_to_one() {
        assert_eq!(parse_args(&args(&[])), Some(1));
    }

    #[test]
    fn workers_take_a_count() {
        assert_eq!(parse_args(&args(&["--workers", "3"])), Some(3));
        assert_eq!(parse_args(&args(&["--workers", "1"])), Some(1));
    }

    #[test]
    fn bad_workers_arguments_are_refused() {
        assert_eq!(parse_args(&args(&["--workers", "0"])), None);
        assert_eq!(parse_args(&args(&["--workers", "abc"])), None);
        assert_eq!(parse_args(&args(&["--workers"])), None);
        assert_eq!(parse_args(&args(&["--workers", "-1"])), None);
        assert_eq!(parse_args(&args(&["--workers", "+2"])), None);
        assert_eq!(parse_args(&args(&["--workers", ""])), None);
        assert_eq!(parse_args(&args(&["--workers", "2", "extra"])), None);
        assert_eq!(
            parse_args(&args(&["--workers", "2", "--workers", "3"])),
            None
        );
        assert_eq!(parse_args(&args(&["--workers=2"])), None);
        assert_eq!(parse_args(&args(&["--bogus"])), None);
    }

    #[test]
    fn e2e_not_affected_line() {
        assert_eq!(
            super::e2e_not_affected_line("changed: docs → no tests"),
            "e2e: not affected (changed: docs → no tests)"
        );
    }

    /// A stand-in core that counts its drops.
    struct Counted<'a>(&'a Cell<usize>);

    impl Drop for Counted<'_> {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    #[test]
    fn a_core_that_does_not_start_stops_the_started_ones() {
        let dropped = Cell::new(0);
        let calls = Cell::new(0);
        let started = start_cores(3, |i| {
            calls.set(calls.get() + 1);
            (i == 0).then(|| Counted(&dropped))
        });
        assert_eq!(started.err(), Some(1));
        assert_eq!(dropped.get(), 1, "w0 is stopped");
        assert_eq!(calls.get(), 2, "w2 is not started");
    }

    #[test]
    fn every_core_starts_in_order() {
        let dropped = Cell::new(0);
        let mut order = Vec::new();
        let started = start_cores(3, |i| {
            order.push(i);
            Some(Counted(&dropped))
        });
        assert_eq!(started.map(|cores| cores.len()).ok(), Some(3));
        assert_eq!(order, [0, 1, 2]);
        assert_eq!(dropped.get(), 3);
    }

    #[test]
    fn cores_json_has_one_element_per_worker() {
        let infos: Vec<CoreInfo> = (0..2u16)
            .map(|i| {
                let dir = PathBuf::from("temp").join(format!("w{i}"));
                CoreInfo {
                    url: format!("http://127.0.0.1:{}", 5000 + i),
                    password: format!("e2e-1f-w{i}"),
                    session_script: dir.join("session-script.json"),
                    quota_script: dir.join("quota-script.json"),
                    work: dir.join("work"),
                    home: dir.join("home"),
                    data: dir.join("data"),
                    services_port: 6000 + i,
                }
            })
            .collect();
        let value: serde_json::Value = serde_json::from_str(&cores_json(&infos)).unwrap();
        let array = value.as_array().expect("an array");
        assert_eq!(array.len(), 2);
        for (i, core) in array.iter().enumerate() {
            let object = core.as_object().expect("an object");
            let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
            keys.sort();
            assert_eq!(
                keys,
                [
                    "dataDir",
                    "home",
                    "password",
                    "quotaScript",
                    "servicesPort",
                    "sessionScript",
                    "url",
                    "workDir"
                ]
            );
            assert!(object.values().all(serde_json::Value::is_string), "{core}");
            let dir = PathBuf::from("temp").join(format!("w{i}"));
            let field = |key: &str| PathBuf::from(object[key].as_str().unwrap());
            assert_eq!(object["url"], format!("http://127.0.0.1:{}", 5000 + i));
            assert_eq!(object["password"], format!("e2e-1f-w{i}"));
            assert_eq!(field("sessionScript"), dir.join("session-script.json"));
            assert_eq!(field("quotaScript"), dir.join("quota-script.json"));
            assert_eq!(field("workDir"), dir.join("work"));
            assert_eq!(field("home"), dir.join("home"));
            assert_eq!(field("dataDir"), dir.join("data"));
            assert_eq!(object["servicesPort"], (6000 + i).to_string());
        }
        assert_ne!(array[0]["password"], array[1]["password"]);
    }
}
