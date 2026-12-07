//! `_installer` on the fake platform. Every test gets its data folder from `test_data_dir`, which
//! refuses a missing one and the user's real `~/.alweice-hub`.

use std::sync::Arc;
use std::time::SystemTime;

use hub_core::{RunningServer, ServeOptions, serve, time};
use hub_platform::FakeState;

use super::*;

const FAST: Timing = Timing {
    quit_limit: Duration::from_millis(300),
    kill_wait: Duration::from_millis(300),
    start_limit: Duration::from_millis(1500),
    poll: Duration::from_millis(20),
    probe_timeout: Duration::from_secs(1),
};

/// The data folder `platform` uses. Panics when it has none (the fake's stand-in for HUB_DATA_DIR
/// not being set) or when it is `<home>/.alweice-hub` of the fake's or the real user's home.
fn test_data_dir(platform: &Platform) -> PathBuf {
    let real_home = Platform::native().paths.home().ok();
    let fake_home = platform.paths.home().ok();
    guarded_data_dir(
        platform.data_dir_override.as_deref(),
        &[real_home, fake_home]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>(),
    )
}

fn guarded_data_dir(dir: Option<&Path>, homes: &[PathBuf]) -> PathBuf {
    let dir = dir.expect("_installer tests need HUB_DATA_DIR set to a temporary folder");
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    for home in homes {
        let real = home.join(".alweice-hub");
        if canon(dir) == canon(&real) || dir == real {
            panic!(
                "HUB_DATA_DIR is the user's real data folder {}",
                real.display()
            );
        }
    }
    dir.to_path_buf()
}

#[test]
#[should_panic(expected = "need HUB_DATA_DIR")]
fn guard_refuses_a_missing_data_dir() {
    guarded_data_dir(None, &[]);
}

#[test]
#[should_panic(expected = "the user's real data folder")]
fn guard_refuses_the_real_data_dir() {
    let home = PathBuf::from("some-home");
    guarded_data_dir(Some(&home.join(".alweice-hub")), &[home]);
}

#[test]
#[should_panic(expected = "need HUB_DATA_DIR")]
fn guard_refuses_a_platform_without_data_dir() {
    let platform = Platform::fake(FakeState::new(PathBuf::from("home")));
    test_data_dir(&platform);
}

struct Env {
    _root: tempfile::TempDir,
    state: FakeState,
    platform: Arc<Platform>,
    data_dir: PathBuf,
    /// `<root>/Alweice Hub/Alweice Hub.exe`
    app: PathBuf,
}

impl Env {
    fn new() -> Env {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("Alweice Hub");
        std::fs::create_dir_all(folder.join("bin")).unwrap();
        let app = folder.join("Alweice Hub.exe");
        std::fs::write(&app, b"stand-in").unwrap();
        let state =
            FakeState::new(root.path().join("home")).with_data_dir(root.path().join("data hub"));
        let platform = Arc::new(Platform::fake(state.clone()));
        let data_dir = test_data_dir(&platform);
        Env {
            _root: root,
            state,
            platform,
            data_dir,
            app,
        }
    }

    fn bin(&self) -> PathBuf {
        self.app.parent().unwrap().join("bin")
    }

    async fn run(&self, args: &[&str]) -> Outcome {
        let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        run(&argv, &self.platform, Some(&self.app), &FAST).await
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.data_dir.join("logs").join("hub.log")).unwrap_or_default()
    }

    fn record(&self) -> Option<DesktopFile> {
        files::read_desktop_file(&self.data_dir)
    }

    /// `desktop.json` for `pid` started at `started`.
    fn write_record(&self, pid: Option<u32>, started: SystemTime, port: Option<u16>) {
        files::write_desktop_file(
            &self.data_dir,
            &DesktopFile {
                app: self.app.to_string_lossy().into_owned(),
                pid,
                started_at: pid.map(|_| time::format_time(started)),
                port,
                window_open: false,
            },
        )
        .unwrap();
    }

    /// The app running as pid 42, recorded in `desktop.json`.
    fn app_running(&self) -> u32 {
        let t = SystemTime::now();
        self.state.add_process(42, self.app.clone(), t);
        self.write_record(Some(42), t, Some(7801));
        42
    }

    /// Every spawned app writes `desktop.json` the way the real one does once its core is up on
    /// `port`.
    fn app_starts_with_core_on(&self, port: u16) {
        let data_dir = self.data_dir.clone();
        let app = self.app.clone();
        self.state.on_spawn(move |pid, exe, args| {
            if exe != app || args.first().is_some_and(|a| a.starts_with("--quit")) {
                return;
            }
            files::write_desktop_file(
                &data_dir,
                &DesktopFile {
                    app: app.to_string_lossy().into_owned(),
                    pid: Some(pid),
                    started_at: Some(time::now()),
                    port: Some(port),
                    window_open: false,
                },
            )
            .unwrap();
        });
    }

    fn set_entry(&self, args: &[&str]) {
        let mut argv = vec![self.app.to_string_lossy().into_owned()];
        argv.extend(args.iter().map(|s| s.to_string()));
        self.platform
            .autostart
            .register(AutostartItem::Desktop, &argv)
            .unwrap();
    }

    fn entry(&self) -> Option<Vec<String>> {
        self.state.autostart_entry(AutostartItem::Desktop)
    }

    fn spawned_args(&self) -> Vec<Vec<String>> {
        self.state
            .spawned()
            .into_iter()
            .filter(|(exe, _)| *exe == self.app)
            .map(|(_, args)| args)
            .collect()
    }
}

/// A real core for `data_dir`, so the probe answers `Running`.
async fn core(env: &Env) -> RunningServer {
    serve(
        ServeOptions {
            port: 0,
            data_dir: env.data_dir.clone(),
            allow_stop: false,
            update_check: false,
        },
        env.platform.clone(),
    )
    .await
    .unwrap()
}

/// A port nobody listens on.
fn closed_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

// check-npm

fn npm_dir(env: &Env, name: &str) -> PathBuf {
    let dir = env._root.path().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("alweice-hub.cmd"), b"@echo off").unwrap();
    dir
}

#[tokio::test]
async fn check_npm_finds_another_cli() {
    let env = Env::new();
    env.state
        .set_exe_names("alweice-hub.cmd", "alweice-hubw.exe");
    let npm = npm_dir(&env, "npm");
    env.state.set_path_dirs(vec![env.bin(), npm.clone()]);
    let bin = env.bin().to_string_lossy().into_owned();
    let o = env.run(&["check-npm", "--exclude", &bin]).await;
    assert_eq!(o.code, 3);
    assert_eq!(
        o.stdout,
        vec![npm.join("alweice-hub.cmd").display().to_string()]
    );
}

#[tokio::test]
async fn check_npm_ignores_the_excluded_dir() {
    let env = Env::new();
    env.state
        .set_exe_names("alweice-hub.cmd", "alweice-hubw.exe");
    let own = npm_dir(&env, "own bin");
    env.state.set_path_dirs(vec![own.clone()]);
    let o = env
        .run(&["check-npm", "--exclude", &own.to_string_lossy()])
        .await;
    assert_eq!(o, Outcome::default());
    env.state.set_path_dirs(vec![]);
    let o = env
        .run(&["check-npm", "--exclude", &own.to_string_lossy()])
        .await;
    assert_eq!(o, Outcome::default());
}

#[tokio::test]
async fn check_npm_needs_exclude() {
    let env = Env::new();
    assert_eq!(env.run(&["check-npm"]).await.code, 1);
    assert_eq!(env.run(&["check-npm", "--exclude"]).await.code, 1);
    assert_eq!(env.run(&["check-npm", "--port", "7801"]).await.code, 1);
}

/// Through the CLI's entry point: this test binary is not `<folder>\bin\alweice-hub.exe`, and a
/// `desktop.json` naming an existing app would make an npm command refuse. `check-npm` runs
/// anyway and leaves the data folder alone.
#[test]
fn check_npm_runs_outside_the_install_and_writes_nothing() {
    let env = Env::new();
    env.state
        .set_exe_names("alweice-hub.cmd", "alweice-hubw.exe");
    let npm = npm_dir(&env, "npm");
    let excluded = env.bin().to_string_lossy().into_owned();
    let argv = strings(&["_installer", "check-npm", "--exclude", &excluded]);

    assert!(!env.data_dir.exists());
    env.state.set_path_dirs(vec![npm]);
    assert_eq!(crate::main_with(&argv, env.platform.clone()), 3);
    env.state.set_path_dirs(vec![]);
    assert_eq!(crate::main_with(&argv, env.platform.clone()), 0);
    assert!(!env.data_dir.exists(), "check-npm created the data folder");

    env.write_record(None, SystemTime::now(), None);
    let before = std::fs::read(files::desktop_file_path(&env.data_dir)).unwrap();
    env.state.set_path_dirs(vec![npm_dir(&env, "npm2")]);
    assert_eq!(crate::main_with(&argv, env.platform.clone()), 3);
    env.state.set_path_dirs(vec![]);
    assert_eq!(crate::main_with(&argv, env.platform.clone()), 0);
    assert!(!env.data_dir.join("logs").join("hub.log").exists());
    assert_eq!(
        std::fs::read(files::desktop_file_path(&env.data_dir)).unwrap(),
        before
    );
}

// Outside an install

#[tokio::test]
async fn other_commands_refuse_outside_the_install() {
    let env = Env::new();
    for command in ["stop", "post-install", "resume", "uninstall"] {
        let argv = strings(&[command]);
        let o = run(&argv, &env.platform, None, &FAST).await;
        assert_eq!(o.code, 1, "{command}");
        assert!(o.stdout.is_empty(), "{command}: {o:?}");
        assert_eq!(
            o.stderr,
            vec![format!(
                "_installer {command} only runs from the desktop app's installation."
            )]
        );
    }
    assert!(!env.data_dir.exists());
    assert!(env.state.spawned().is_empty());
    assert_eq!(env.entry(), None);
}

#[test]
fn installer_is_routed_before_the_mode_and_not_in_the_usage() {
    let env = Env::new();
    let argv = strings(&["_installer", "stop"]);
    assert_eq!(crate::main_with(&argv, env.platform.clone()), 1);
    assert!(!env.data_dir.exists());
    assert!(!crate::usage().contains("_installer"));
    assert!(!crate::desktop_mode::usage().contains("_installer"));
}

#[tokio::test]
async fn unknown_installer_command() {
    let env = Env::new();
    assert_eq!(env.run(&["nope"]).await.code, 1);
    assert_eq!(env.run(&[]).await.code, 1);
    assert!(!env.data_dir.exists());
}

// stop

#[tokio::test]
async fn stop_when_not_running() {
    let env = Env::new();
    let o = env.run(&["stop"]).await;
    assert_eq!(o, Outcome::out(0, "Not running."));
    assert!(env.state.spawned().is_empty());
    let log = env.log();
    assert!(log.contains(" installer: stop\n"), "{log}");
    assert!(log.contains(" installer: stop exit 0\n"), "{log}");

    // A record whose process is gone is not running either.
    env.write_record(Some(77), SystemTime::now(), Some(7801));
    assert_eq!(env.run(&["stop"]).await.code, 0);
    assert!(env.state.spawned().is_empty());
}

#[tokio::test]
async fn stop_asks_for_quit_for_update() {
    let env = Env::new();
    let pid = env.app_running();
    let state = env.state.clone();
    env.state.on_spawn(move |_, _, args| {
        if args == ["--quit-for-update"] {
            state.remove_process(pid);
        }
    });
    let before = env.record();
    let o = env.run(&["stop"]).await;
    assert_eq!(o, Outcome::out(0, "Stopped."));
    assert_eq!(env.spawned_args(), vec![strings(&["--quit-for-update"])]);
    assert!(env.state.killed().is_empty());
    assert_eq!(env.record(), before, "_installer changed desktop.json");
}

#[tokio::test]
async fn stop_forces_an_app_that_does_not_quit() {
    let env = Env::new();
    let pid = env.app_running();
    let o = env.run(&["stop"]).await;
    assert_eq!(o, Outcome::out(0, "Stopped (forced)."));
    assert_eq!(env.state.killed(), vec![pid]);
}

#[tokio::test]
async fn stop_does_not_force_what_is_no_longer_the_app() {
    let env = Env::new();
    let pid = env.app_running();
    let state = env.state.clone();
    let started = env.record().unwrap().started_at.unwrap();
    let other = env._root.path().join("other.exe");
    env.state.on_spawn(move |_, _, _| {
        state.add_process(pid, other.clone(), time::parse_time(&started).unwrap());
    });
    let o = env.run(&["stop"]).await;
    assert_eq!(o.code, 1);
    assert!(env.state.killed().is_empty());
    let last = o.stdout.last().unwrap();
    assert!(last.starts_with("Alweice Hub did not quit. See "), "{last}");
    assert!(env.log().contains(" installer: stop exit 1\n"));
}

// post-install

#[tokio::test]
async fn post_install_keeps_the_port_of_the_login_item() {
    let env = Env::new();
    env.set_entry(&["--background", "--port", "7811"]);
    let o = env.run(&["post-install"]).await;
    assert_eq!(o.code, 0, "{o:?}");
    assert_eq!(
        env.entry().unwrap(),
        strings(&[&env.app.to_string_lossy(), "--background", "--port", "7811"])
    );
}

#[tokio::test]
async fn post_install_without_a_port_writes_none() {
    let env = Env::new();
    env.set_entry(&["--background"]);
    assert_eq!(env.run(&["post-install"]).await.code, 0);
    assert_eq!(
        env.entry().unwrap(),
        strings(&[&env.app.to_string_lossy(), "--background"])
    );
    // No login item at all: the same.
    env.platform
        .autostart
        .unregister(AutostartItem::Desktop)
        .unwrap();
    assert_eq!(env.run(&["post-install"]).await.code, 0);
    assert_eq!(
        env.entry().unwrap(),
        strings(&[&env.app.to_string_lossy(), "--background"])
    );
}

#[tokio::test]
async fn post_install_port_argument_wins() {
    let env = Env::new();
    env.set_entry(&["--background", "--port", "7811"]);
    assert_eq!(env.run(&["post-install", "--port", "7812"]).await.code, 0);
    assert_eq!(
        env.entry().unwrap(),
        strings(&[&env.app.to_string_lossy(), "--background", "--port", "7812"])
    );
}

#[tokio::test]
async fn post_install_adds_bin_to_path() {
    let env = Env::new();
    env.state.set_user_path(r"C:\x");
    assert_eq!(env.run(&["post-install"]).await.code, 0);
    assert_eq!(
        env.state.user_path(),
        format!(r"C:\x;{}", env.bin().display())
    );
    assert_eq!(env.run(&["post-install"]).await.code, 0);
    assert_eq!(
        env.state.user_path(),
        format!(r"C:\x;{}", env.bin().display())
    );
}

#[tokio::test]
async fn post_install_fresh_starts_in_the_background() {
    for leftover in [false, true] {
        let env = Env::new();
        if leftover {
            env.write_record(None, SystemTime::now(), None);
        }
        let server = core(&env).await;
        env.app_starts_with_core_on(server.port);
        let o = env
            .run(&["post-install", "--fresh", "--port", "7811"])
            .await;
        assert_eq!(o, Outcome::out(0, "Alweice Hub is running."));
        assert_eq!(
            env.spawned_args(),
            vec![strings(&["--background", "--port", "7811"])]
        );
        let log = env.log();
        assert!(
            log.contains(" installer: post-install --fresh --port 7811\n"),
            "{log}"
        );
        assert!(log.contains(" installer: post-install exit 0\n"), "{log}");
        server.shutdown.cancel();
    }
}

#[tokio::test]
async fn post_install_without_record_does_not_start() {
    let env = Env::new();
    let o = env.run(&["post-install"]).await;
    assert_eq!(o.code, 0);
    assert!(env.state.spawned().is_empty());
}

#[tokio::test]
async fn post_install_brings_back_an_app_that_was_running() {
    let env = Env::new();
    env.set_entry(&["--background", "--port", "7811"]);
    env.write_record(Some(77), SystemTime::now(), Some(7811));
    let server = core(&env).await;
    env.app_starts_with_core_on(server.port);
    let o = env.run(&["post-install"]).await;
    assert_eq!(o, Outcome::out(0, "Alweice Hub is running."));
    assert_eq!(
        env.spawned_args(),
        vec![strings(&["--resume", "--port", "7811"])]
    );
    server.shutdown.cancel();
}

#[tokio::test]
async fn post_install_after_quit_does_not_start() {
    let env = Env::new();
    env.write_record(None, SystemTime::now(), None);
    let o = env.run(&["post-install"]).await;
    assert_eq!(o.code, 0);
    assert!(env.state.spawned().is_empty());
}

#[tokio::test]
async fn post_install_reports_an_app_that_does_not_answer() {
    let env = Env::new();
    env.app_starts_with_core_on(closed_port());
    let o = env.run(&["post-install", "--fresh"]).await;
    assert_eq!(o.code, 1);
    let log_file = env.data_dir.join("logs").join("hub.log");
    let want = format!("Alweice Hub did not start. See {}", log_file.display());
    assert_eq!(o.stdout.last(), Some(&want));
    let log = env.log();
    assert!(log.contains(&format!(" installer: {want}\n")), "{log}");
    assert!(log.contains(" installer: post-install exit 1\n"), "{log}");
}

#[tokio::test]
async fn post_install_reports_a_login_item_it_cannot_write() {
    let env = Env::new();
    env.state.set_autostart_available(false);
    let o = env.run(&["post-install", "--fresh"]).await;
    assert_eq!(o.code, 1);
    let last = o.stdout.last().unwrap();
    assert!(
        last.starts_with("Cannot register the login item: "),
        "{last}"
    );
    assert!(last.contains(" See "), "{last}");
    assert!(env.state.spawned().is_empty());
}

// resume

#[tokio::test]
async fn resume_follows_the_record() {
    // No record, or the app quit (pid null): nothing starts.
    let env = Env::new();
    assert_eq!(env.run(&["resume"]).await.code, 0);
    env.write_record(None, SystemTime::now(), None);
    assert_eq!(env.run(&["resume"]).await.code, 0);
    assert!(env.state.spawned().is_empty());

    // The recorded process is gone: it was running before the installer ended it.
    let server = core(&env).await;
    env.app_starts_with_core_on(server.port);
    env.write_record(Some(77), SystemTime::now(), Some(7801));
    let o = env.run(&["resume", "--port", "7813"]).await;
    assert_eq!(o, Outcome::out(0, "Alweice Hub is running."));
    assert_eq!(
        env.spawned_args(),
        vec![strings(&["--resume", "--port", "7813"])]
    );
    let log = env.log();
    assert!(log.contains(" installer: resume --port 7813\n"), "{log}");
    assert!(log.contains(" installer: resume exit 0\n"), "{log}");
    server.shutdown.cancel();
}

#[tokio::test]
async fn resume_takes_the_port_from_the_login_item() {
    let env = Env::new();
    env.set_entry(&["--background", "--port", "7814"]);
    let server = core(&env).await;
    env.app_starts_with_core_on(server.port);
    env.write_record(Some(77), SystemTime::now(), Some(7801));
    assert_eq!(env.run(&["resume"]).await.code, 0);
    assert_eq!(
        env.spawned_args(),
        vec![strings(&["--resume", "--port", "7814"])]
    );
    server.shutdown.cancel();
}

#[tokio::test]
async fn resume_starts_when_the_pid_was_reused() {
    let env = Env::new();
    let recorded = SystemTime::now() - Duration::from_secs(3600);
    env.state
        .add_process(77, env._root.path().join("other.exe"), SystemTime::now());
    env.write_record(Some(77), recorded, Some(7801));
    let server = core(&env).await;
    env.app_starts_with_core_on(server.port);
    assert_eq!(env.run(&["resume"]).await.code, 0);
    assert_eq!(env.spawned_args(), vec![strings(&["--resume"])]);
    server.shutdown.cancel();
}

#[tokio::test]
async fn resume_leaves_a_running_app_alone() {
    let env = Env::new();
    env.app_running();
    let o = env.run(&["resume"]).await;
    assert_eq!(o, Outcome::out(0, "Alweice Hub is running."));
    assert!(env.state.spawned().is_empty());
}

#[tokio::test]
async fn resume_reports_an_app_that_does_not_answer() {
    let env = Env::new();
    env.app_starts_with_core_on(closed_port());
    env.write_record(Some(77), SystemTime::now(), Some(7801));
    let o = env.run(&["resume"]).await;
    assert_eq!(o.code, 1);
    let want = format!(
        "Alweice Hub did not start. See {}",
        env.data_dir.join("logs").join("hub.log").display()
    );
    assert_eq!(o.stdout.last(), Some(&want));
    assert!(env.log().contains(&format!(" installer: {want}\n")));
}

// uninstall

#[tokio::test]
async fn uninstall_removes_what_the_installer_added() {
    let env = Env::new();
    let pid = env.app_running();
    let state = env.state.clone();
    env.state.on_spawn(move |_, _, args| {
        if args == ["--quit"] {
            state.remove_process(pid);
        }
    });
    env.set_entry(&["--background"]);
    env.platform
        .autostart
        .register(AutostartItem::Npm, &strings(&["dummy"]))
        .unwrap();
    env.state
        .set_user_path(&format!(r"C:\x;{};;C:\y", env.bin().display()));
    std::fs::write(env.data_dir.join("marker.txt"), b"keep").unwrap();

    let o = env.run(&["uninstall"]).await;
    assert_eq!(o.code, 0);
    assert_eq!(env.spawned_args(), vec![strings(&["--quit"])]);
    assert_eq!(env.entry(), None);
    assert_eq!(
        env.state.autostart_entry(AutostartItem::Npm),
        Some(strings(&["dummy"]))
    );
    assert_eq!(env.state.user_path(), r"C:\x;;C:\y");
    assert!(!files::desktop_file_path(&env.data_dir).exists());
    assert!(env.data_dir.join("marker.txt").exists());
    let log = env.log();
    assert!(log.contains(" installer: uninstall\n"), "{log}");
    assert!(log.contains(" installer: uninstall exit 0\n"), "{log}");
}

#[tokio::test]
async fn uninstall_goes_on_after_a_failed_step() {
    let env = Env::new();
    env.write_record(None, SystemTime::now(), None);
    env.state.set_user_path(&env.bin().display().to_string());
    env.state.set_autostart_available(false);
    let o = env.run(&["uninstall"]).await;
    assert_eq!(o.code, 0);
    assert_eq!(env.state.user_path(), "");
    assert!(!files::desktop_file_path(&env.data_dir).exists());
    assert!(
        env.log()
            .contains(" installer: cannot remove the login item: ")
    );
}

// Arguments

#[tokio::test]
async fn bad_ports_are_refused() {
    let env = Env::new();
    for port in ["0", "70000", "abc", ""] {
        for command in ["post-install", "resume"] {
            let o = env.run(&[command, "--port", port]).await;
            assert_eq!(o.code, 1, "{command} --port {port:?}");
        }
    }
    assert_eq!(env.run(&["post-install", "--port"]).await.code, 1);
    assert_eq!(env.run(&["resume", "--fresh"]).await.code, 1);
    assert_eq!(env.run(&["stop", "--port", "7811"]).await.code, 1);
    assert_eq!(env.run(&["uninstall", "x"]).await.code, 1);
    assert!(env.state.spawned().is_empty());
    assert_eq!(env.entry(), None);
}

#[test]
fn port_pair_in_argv() {
    assert_eq!(
        port_in_argv(&strings(&["app", "--background", "--port", "7811"])),
        Some(7811)
    );
    assert_eq!(port_in_argv(&strings(&["app", "--background"])), None);
    assert_eq!(port_in_argv(&strings(&["app", "--port", "x"])), None);
    assert_eq!(port_in_argv(&strings(&["app", "--port"])), None);
}

#[tokio::test]
async fn post_install_failing_on_update_still_brings_the_app_back() {
    let env = Env::new();
    env.write_record(Some(77), SystemTime::now(), Some(7801));
    let server = core(&env).await;
    env.app_starts_with_core_on(server.port);
    env.state.set_autostart_available(false);
    let o = env.run(&["post-install", "--port", "7811"]).await;
    assert_eq!(o.code, 1);
    let last = o.stdout.last().unwrap();
    assert!(
        last.starts_with("Cannot register the login item: "),
        "{last}"
    );
    assert_eq!(
        env.spawned_args(),
        vec![strings(&["--resume", "--port", "7811"])]
    );
    server.shutdown.cancel();
}

#[tokio::test]
async fn post_install_failing_on_a_fresh_install_starts_nothing() {
    let env = Env::new();
    env.write_record(Some(77), SystemTime::now(), Some(7801));
    env.state.set_autostart_available(false);
    assert_eq!(env.run(&["post-install", "--fresh"]).await.code, 1);
    assert!(env.state.spawned().is_empty());
}

#[test]
fn uninstall_without_a_data_folder_still_cleans_up() {
    let env = Env::new();
    env.set_entry(&["--background"]);
    env.state
        .set_user_path(&format!(r"C:\x;{}", env.bin().display()));
    let o = uninstall_without_data(
        &env.platform,
        &env.app,
        &hub_platform::PlatformError::Failed("no home".to_string()),
    );
    assert_eq!(o.code, 0);
    assert_eq!(o.stdout.last().map(String::as_str), Some("Removed."));
    assert_eq!(env.entry(), None);
    assert_eq!(env.state.user_path(), r"C:\x");
}

#[tokio::test]
async fn post_install_with_a_bad_port_on_update_still_brings_the_app_back() {
    let env = Env::new();
    env.set_entry(&["--background", "--port", "7811"]);
    env.write_record(Some(77), SystemTime::now(), Some(7811));
    let server = core(&env).await;
    env.app_starts_with_core_on(server.port);
    let o = env.run(&["post-install", "--port", "abc"]).await;
    assert_eq!(o.code, 1);
    assert!(
        o.stdout
            .last()
            .unwrap()
            .starts_with("--port needs a number")
    );
    assert_eq!(
        env.spawned_args(),
        vec![strings(&["--resume", "--port", "7811"])]
    );
    server.shutdown.cancel();
}

#[tokio::test]
async fn post_install_refuses_a_folder_path_cannot_hold() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("a;b").join("Alweice Hub");
    std::fs::create_dir_all(folder.join("bin")).unwrap();
    let app = folder.join("Alweice Hub.exe");
    std::fs::write(&app, b"stand-in").unwrap();
    let state = FakeState::new(root.path().join("home")).with_data_dir(root.path().join("data"));
    let platform = Platform::fake(state.clone());
    test_data_dir(&platform);
    let argv = strings(&["post-install", "--fresh"]);
    let o = run(&argv, &platform, Some(&app), &FAST).await;
    assert_eq!(o.code, 1);
    assert!(o.stdout.last().unwrap().starts_with("Cannot add "), "{o:?}");
    assert_eq!(state.user_path(), "");
    assert!(state.spawned().is_empty());
}
