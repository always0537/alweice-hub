#![cfg(feature = "test-hooks")]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use common::{DataDir, text};

fn real_os() -> bool {
    std::env::var("HUB_TEST_REAL_OS").as_deref() == Ok("1")
}

/// The clock ticks every 100 ns on Windows: two tests can read the same time.
fn suffix() -> String {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{}-{nanos}-{n}", std::process::id())
}

fn install(data: &Path) -> PathBuf {
    let exe = data
        .join("bin")
        .join(format!("alweice-hub{}", std::env::consts::EXE_SUFFIX));
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    common::copy_this_build(&exe);
    exe
}

fn run_named(d: &DataDir, names: &(String, String), args: &[&str]) -> Output {
    common::hub(&d.path(), args)
        .env("HUB_TEST_RUN_VALUE", &names.0)
        .env("HUB_TEST_SERVICE_NAME", &names.1)
        .output()
        .unwrap()
}

fn test_names() -> (String, String) {
    let s = suffix();
    (
        format!("AlweiceHubTest-{s}"),
        format!("alweice-hub-test-{s}"),
    )
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::time::{Duration, Instant};

    struct Cleanup(String);

    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = hub_platform::native().run_value_remove(&self.0);
            let _ = hub_platform::testing::remove_startup_approved(&self.0);
        }
    }

    fn login_line(out: &Output) -> String {
        text(&out.stdout)
            .lines()
            .find(|l| l.starts_with("Starts at login: "))
            .unwrap_or_default()
            .to_string()
    }

    #[test]
    #[ignore]
    fn autostart_writes_and_removes_the_run_value() {
        if !real_os() {
            return;
        }
        let d = DataDir::new();
        let names = test_names();
        let _cleanup = Cleanup(names.0.clone());
        let exe = install(&d.path());
        let p = hub_platform::native();

        let out = run_named(&d, &names, &["config", "set", "autostart", "on"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "Alweice Hub will start at login.\n");
        assert_eq!(
            p.run_value_get(&names.0).unwrap(),
            Some(format!(
                "\"{}\" serve --data-dir \"{}\"",
                exe.display(),
                d.path().display()
            ))
        );
        let out = run_named(&d, &names, &["status"]);
        assert_eq!(login_line(&out), "Starts at login: on");

        hub_platform::testing::set_startup_approved(&names.0, true).unwrap();
        let out = run_named(&d, &names, &["status"]);
        assert_eq!(
            login_line(&out),
            "Starts at login: off (disabled in Task Manager)"
        );
        assert!(
            text(&out.stdout).contains(
                "The setting says on, but login start is off. Run: alweice-hub config set autostart on"
            ),
            "{}",
            text(&out.stdout)
        );
        hub_platform::testing::remove_startup_approved(&names.0).unwrap();

        let out = run_named(&d, &names, &["config", "set", "autostart", "off"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "Alweice Hub will not start at login.\n");
        assert_eq!(p.run_value_get(&names.0).unwrap(), None);
        assert_eq!(
            login_line(&run_named(&d, &names, &["status"])),
            "Starts at login: off"
        );
        let out = run_named(&d, &names, &["config", "set", "autostart", "off"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
    }

    fn startup_approved_exists(name: &str) -> bool {
        Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
                "/v",
                name,
            ])
            .output()
            .unwrap()
            .status
            .success()
    }

    #[test]
    #[ignore]
    fn autostart_on_undoes_disabled_in_task_manager() {
        if !real_os() {
            return;
        }
        let d = DataDir::new();
        let names = test_names();
        let _cleanup = Cleanup(names.0.clone());
        install(&d.path());
        let out = run_named(&d, &names, &["config", "set", "autostart", "on"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        hub_platform::testing::set_startup_approved(&names.0, true).unwrap();
        assert!(startup_approved_exists(&names.0));
        let out = run_named(&d, &names, &["status"]);
        assert_eq!(
            login_line(&out),
            "Starts at login: off (disabled in Task Manager)"
        );
        assert!(
            text(&out.stdout).contains("Run: alweice-hub config set autostart on"),
            "{}",
            text(&out.stdout)
        );

        let out = run_named(&d, &names, &["config", "set", "autostart", "on"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert!(!startup_approved_exists(&names.0));
        assert_eq!(
            login_line(&run_named(&d, &names, &["status"])),
            "Starts at login: on"
        );
    }

    #[test]
    #[ignore]
    fn a_core_started_like_explorer_has_no_console_window() {
        if !real_os() {
            return;
        }
        let d = DataDir::new();
        let exe = install(&d.path());
        let report = d.dir.path().join("console.txt");
        let port = common::free_port();
        let quote = |p: &Path| p.display().to_string().replace('\'', "''");
        let script = format!(
            "Start-Process -FilePath '{}' -ArgumentList 'serve','--data-dir','\"{}\"','--port','{port}'",
            quote(&exe),
            quote(&d.path())
        );
        let out = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .env("HUB_TEST_REPORT_CONSOLE", &report)
            .env_remove("HUB_DATA_DIR")
            .env_remove("HUB_PORT")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", text(&out.stderr));
        let deadline = Instant::now() + Duration::from_secs(30);
        while !(report.exists() && d.path().join("core.json").exists()) {
            assert!(Instant::now() < deadline, "the core did not start");
            std::thread::sleep(Duration::from_millis(100));
        }
        let reported = std::fs::read_to_string(&report).unwrap();
        assert_eq!(reported, "console=false");

        let out = Command::new("cmd")
            .args(["/d", "/c"])
            .arg(&exe)
            .arg("--version")
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(
            text(&out.stdout).trim(),
            format!("alweice-hub {}", env!("CARGO_PKG_VERSION"))
        );
    }
}

#[cfg(unix)]
mod linux {
    use super::*;
    use std::time::{Duration, Instant};

    fn systemctl(args: &[&str]) -> Output {
        Command::new("systemctl")
            .arg("--user")
            .args(args)
            .output()
            .unwrap()
    }

    fn user() -> String {
        text(&Command::new("id").arg("-un").output().unwrap().stdout)
            .trim()
            .to_string()
    }

    fn linger_line(user: &str) -> String {
        text(
            &Command::new("loginctl")
                .args(["show-user", user, "-p", "Linger"])
                .output()
                .unwrap()
                .stdout,
        )
        .trim()
        .to_string()
    }

    struct Cleanup(String);

    impl Drop for Cleanup {
        fn drop(&mut self) {
            let unit = format!("{}.service", self.0);
            let _ = systemctl(&["stop", &unit]);
            let _ = systemctl(&["disable", &unit]);
            let _ = hub_platform::testing::remove_user_unit(&self.0);
        }
    }

    #[test]
    #[ignore]
    fn autostart_and_start_through_the_user_service() {
        if !real_os() {
            return;
        }
        let d = DataDir::new();
        let names = test_names();
        let unit = format!("{}.service", names.1);
        let _cleanup = Cleanup(names.1.clone());
        install(&d.path());
        let port = common::free_port();
        let out = run_named(&d, &names, &["config", "set", "port", &port.to_string()]);
        assert!(out.status.success());

        let out = run_named(&d, &names, &["config", "set", "autostart", "on"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "Alweice Hub will start at login.\n");
        assert!(systemctl(&["is-enabled", &unit]).status.success());
        assert_eq!(linger_line(&user()), "Linger=yes");
        let out = run_named(&d, &names, &["status"]);
        assert!(
            text(&out.stdout).contains("Starts at login: on\n"),
            "{}",
            text(&out.stdout)
        );
        assert!(!text(&out.stdout).contains("Linger is off"));

        let out = run_named(&d, &names, &["start"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert_eq!(
            text(&systemctl(&["is-active", &unit]).stdout).trim(),
            "active"
        );
        let out = run_named(&d, &names, &["stop"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "Stopped.\n");
        assert_ne!(
            text(&systemctl(&["is-active", &unit]).stdout).trim(),
            "active"
        );

        let out = run_named(&d, &names, &["config", "set", "autostart", "off"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert!(!systemctl(&["is-enabled", &unit]).status.success());
        assert_eq!(linger_line(&user()), "Linger=yes");
    }

    fn comes_true(mut done: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !done() {
            if Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        true
    }

    #[test]
    #[ignore]
    fn a_restart_leaves_the_service() {
        const INSIDE_THE_SERVICE: &str =
            r#"exec > "$2" 2>&1; echo 0 > "$1" && cat /proc/self/cgroup && exec "$3" restart"#;
        if !real_os() {
            return;
        }
        let d = DataDir::new();
        let names = test_names();
        let unit = format!("{}.service", names.1);
        let _cleanup = Cleanup(names.1.clone());
        let exe = install(&d.path());
        let port = common::free_port().to_string();
        for args in [
            &["config", "set", "port", &port][..],
            &["config", "set", "autostart", "on"],
            &["start"],
        ] {
            let out = run_named(&d, &names, args);
            assert!(out.status.success(), "{args:?}: {}", text(&out.stderr));
        }
        let pid = || common::read_core_json(&d.path()).and_then(|core| core["pid"].as_u64());
        let first = pid().unwrap();

        let group = systemctl(&["show", "--property=ControlGroup", "--value", &unit]);
        let members = format!("/sys/fs/cgroup{}/cgroup.procs", text(&group.stdout).trim());
        let printed = d.dir.path().join("printed.txt");
        let out = Command::new("systemd-run")
            .args(["--user", "--collect", "--quiet"])
            .arg(format!("--setenv=HUB_DATA_DIR={}", d.path().display()))
            .arg(format!(
                "--setenv=ALWEICE_HUB_TERMINAL={}",
                d.path().display()
            ))
            .arg(format!("--setenv=HUB_TEST_SERVICE_NAME={}", names.1))
            .args(["sh", "-c", INSIDE_THE_SERVICE, "sh", &members])
            .args([&printed, &exe])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", text(&out.stderr));

        let restarted = comes_true(|| pid().is_some_and(|now| now != first));
        let printed = std::fs::read_to_string(&printed).unwrap_or_default();
        assert!(restarted, "{printed}");
        assert!(printed.contains(&unit), "{printed}");
        assert!(comes_true(|| {
            text(&systemctl(&["is-active", &unit]).stdout).trim() == "active"
        }));
        let out = run_named(&d, &names, &["status"]);
        assert!(
            text(&out.stdout).contains("Running: yes, pid "),
            "{}",
            text(&out.stdout)
        );
    }

    #[test]
    #[ignore]
    fn without_systemd_start_runs_a_detached_core() {
        if !real_os() {
            return;
        }
        let d = DataDir::new();
        let names = test_names();
        let _cleanup = Cleanup(names.1.clone());
        install(&d.path());
        let port = common::free_port();
        run_named(&d, &names, &["config", "set", "port", &port.to_string()]);
        let no_systemd = |args: &[&str]| {
            common::hub(&d.path(), args)
                .env("HUB_TEST_SERVICE_NAME", &names.1)
                .env("HUB_TEST_NO_SYSTEMD", "1")
                .output()
                .unwrap()
        };
        let out = no_systemd(&["start"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        let out = no_systemd(&["status"]);
        let stdout = text(&out.stdout);
        assert!(stdout.contains("Running: yes, pid "), "{stdout}");
        assert!(
            stdout.contains("Starts at login: not available on this machine\n"),
            "{stdout}"
        );
        let unit = format!("{}.service", names.1);
        assert_ne!(
            text(&systemctl(&["is-active", &unit]).stdout).trim(),
            "active"
        );
        let out = no_systemd(&["config", "set", "autostart", "on"]);
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(
            text(&out.stderr).trim(),
            "This machine has no systemd user service; Alweice Hub will not start automatically."
        );
        let out = no_systemd(&["stop"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
    }
}
