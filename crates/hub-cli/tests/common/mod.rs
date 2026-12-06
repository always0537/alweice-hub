//! The only way hub-cli tests start the CLI or a core. Every process gets a temporary
//! HUB_DATA_DIR, an `alweice-hub-test-*` HUB_SERVICE_NAME and HUB_UPDATE_CHECK=off, and every
//! command that touches a port must name one, so nothing reaches the user's real hub on 7800.
#![allow(dead_code)]

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use hub_core::{Probe, probe};
use hub_platform::{DEFAULT_PORT, FakeState, Platform};

pub const CLI: &str = env!("CARGO_BIN_EXE_alweice-hub");
pub const BACKGROUND: &str = env!("CARGO_BIN_EXE_alweice-hubw");

const PROTECTED_ENV: &[&str] = &["HUB_DATA_DIR", "HUB_SERVICE_NAME", "HUB_UPDATE_CHECK"];
const PORT_COMMANDS: &[&str] = &["status", "start", "stop", "restart", "run", "autostart"];

/// For HTTP to the test's own core: the fake connects with the OS's real loopback connect and
/// has no other OS access. Killing and inspecting real processes needs `Platform::native()`.
fn net_platform() -> Platform {
    Platform::fake(FakeState::new(PathBuf::from("unused-home")))
}

fn random() -> u64 {
    RandomState::new().build_hasher().finish()
}

/// A port nobody listens on (the OS chose it, then it was released).
pub fn free_port() -> u16 {
    loop {
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        // 7800 is the user's real hub; tests stay at 7801 and up.
        if port > DEFAULT_PORT {
            return port;
        }
    }
}

fn check_args(args: &[&str]) {
    let touches_port = args.first().is_some_and(|c| PORT_COMMANDS.contains(c));
    let port = args
        .iter()
        .position(|a| *a == "--port")
        .and_then(|i| args.get(i + 1));
    if touches_port && port.is_none() {
        panic!("{args:?} would use the default port 7800; pass --port");
    }
    if port.is_some_and(|p| *p == DEFAULT_PORT.to_string()) {
        panic!("{args:?} names port 7800, the user's real hub");
    }
}

fn check_env(extra_env: &[(&str, &str)]) {
    if let Some((name, _)) = extra_env.iter().find(|(n, _)| PROTECTED_ENV.contains(n)) {
        panic!("extra_env must not override {name}");
    }
}

pub struct Hub {
    root: tempfile::TempDir,
    pub data_dir: PathBuf,
    pub service: String,
    pub port: u16,
    tracked: Mutex<Vec<u32>>,
}

impl Hub {
    pub fn new() -> Hub {
        let root = tempfile::tempdir().unwrap();
        let data_dir = root.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        Hub {
            root,
            data_dir,
            service: format!("alweice-hub-test-{:016x}", random()),
            port: free_port(),
            tracked: Mutex::new(Vec::new()),
        }
    }

    /// A scratch directory next to the data directory, removed with the hub.
    pub fn root(&self) -> &Path {
        self.root.path()
    }

    pub fn port_str(&self) -> String {
        self.port.to_string()
    }

    fn command(&self, exe: Option<&Path>, args: &[&str], extra_env: &[(&str, &str)]) -> Command {
        check_args(args);
        check_env(extra_env);
        let mut cmd = Command::new(exe.unwrap_or(Path::new(CLI)));
        cmd.args(args)
            .env("HUB_DATA_DIR", &self.data_dir)
            .env("HUB_SERVICE_NAME", &self.service)
            .env("HUB_UPDATE_CHECK", "off")
            .stdin(Stdio::null());
        for (name, value) in extra_env {
            cmd.env(name, value);
        }
        cmd
    }

    pub fn cmd(&self, exe: Option<&Path>, args: &[&str]) -> Output {
        self.cmd_env(exe, args, &[])
    }

    pub fn cmd_env(&self, exe: Option<&Path>, args: &[&str], extra_env: &[(&str, &str)]) -> Output {
        self.command(exe, args, extra_env).output().unwrap()
    }

    /// Starts without waiting; the pid is tracked and killed when the hub is dropped.
    pub fn spawn(&self, exe: Option<&Path>, args: &[&str], extra_env: &[(&str, &str)]) -> Child {
        let child = self
            .command(exe, args, extra_env)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        self.track(child.id());
        child
    }

    pub fn track(&self, pid: u32) {
        self.tracked.lock().unwrap().push(pid);
    }

    /// Copies both built entry points into `dir` (like the npm package, or a `runtime/` copy) and
    /// returns the path of `alweice-hub` there.
    pub fn install_copy(&self, dir: &Path) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let mut cli = None;
        for exe in [CLI, BACKGROUND] {
            let name = Path::new(exe).file_name().unwrap();
            let target = dir.join(name);
            std::fs::copy(exe, &target).unwrap();
            if exe == CLI {
                cli = Some(target);
            }
        }
        cli.unwrap()
    }

    pub fn probe_port(&self, port: u16) -> Probe {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let platform = net_platform();
        rt.block_on(probe(
            &platform,
            port,
            Duration::from_secs(2),
            &self.data_dir,
        ))
    }

    pub fn probe(&self) -> Probe {
        self.probe_port(self.port)
    }

    /// Probes every 200 ms until `want` holds or `limit` passes; returns the last result.
    pub fn wait_probe(&self, limit: Duration, want: impl Fn(&Probe) -> bool) -> Probe {
        let started = Instant::now();
        loop {
            let p = self.probe();
            if want(&p) || started.elapsed() > limit {
                return p;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.data_dir.join("logs").join("hub.log")).unwrap_or_default()
    }

    /// `status --json --port <port>` parsed.
    pub fn status_json(&self) -> serde_json::Value {
        let out = self.cmd(None, &["status", "--json", "--port", &self.port_str()]);
        let stdout = String::from_utf8_lossy(&out.stdout);
        serde_json::from_str(stdout.trim())
            .unwrap_or_else(|e| panic!("status --json printed {stdout:?}: {e}"))
    }
}

impl Default for Hub {
    fn default() -> Self {
        Hub::new()
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        let port = self.port_str();
        let _ = self.command(None, &["stop", "--port", &port], &[]).output();
        let _ = self
            .command(None, &["autostart", "off", "--port", &port], &[])
            .output();
        let platform = Platform::native();
        let tracked = std::mem::take(&mut *self.tracked.lock().unwrap_or_else(|e| e.into_inner()));
        for pid in tracked {
            if self.is_ours(&platform, pid) {
                let _ = platform.processes.kill_force(pid);
            }
        }
    }
}

impl Hub {
    /// A tracked pid may have exited and been reused by an unrelated process; only kill one that
    /// still runs a built entry point or something under this hub's folder.
    fn is_ours(&self, platform: &Platform, pid: u32) -> bool {
        let Some(exe) = platform.processes.exe_path(pid) else {
            return false;
        };
        let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let exe = canon(&exe);
        exe == canon(Path::new(CLI))
            || exe == canon(Path::new(BACKGROUND))
            || exe.starts_with(canon(self.root.path()))
    }
}

pub fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Writes a `desktop.json` whose `app` is `app`.
pub fn write_desktop_json(data_dir: &Path, app: &Path) {
    hub_core::files::write_desktop_file(
        data_dir,
        &hub_core::files::DesktopFile {
            app: app.to_string_lossy().into_owned(),
            pid: None,
            started_at: None,
            port: None,
            window_open: false,
        },
    )
    .unwrap();
}

/// Sends the stop request a CLI would send; returns the HTTP status.
pub fn post_stop(port: u16) -> Option<u16> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let platform = net_platform();
    rt.block_on(hub_core::http::request(
        &platform,
        port,
        "POST",
        "/api/hub/stop",
        &[(hub_core::STOP_HEADER, "1")],
        Duration::from_secs(3),
    ))
    .ok()
    .map(|r| r.status)
}

/// Waits up to `limit` for the child to exit.
pub fn wait_exit(child: &mut Child, limit: Duration) -> Option<std::process::ExitStatus> {
    let started = Instant::now();
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Some(status);
        }
        if started.elapsed() > limit {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The first line the child prints on stdout.
pub fn first_line(child: &mut Child) -> String {
    use std::io::BufRead;
    let stdout = child.stdout.take().unwrap();
    let mut line = String::new();
    let _ = std::io::BufReader::new(stdout).read_line(&mut line);
    line.trim_end().to_string()
}
