use std::ffi::OsString;
use std::io::ErrorKind;
use std::net::TcpListener;
use std::time::UNIX_EPOCH;

use super::*;
use crate::DEFAULT_PORT;

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn unit_file_matches_the_template() {
    let argv = strings(&["/home/u/.alweice-hub/runtime/0.2.0/alweice-hub", "run"]);
    assert_eq!(
        format_unit(&argv),
        "[Unit]\n\
         Description=Alweice Hub\n\
         \n\
         [Service]\n\
         ExecStart=\"/home/u/.alweice-hub/runtime/0.2.0/alweice-hub\" \"run\"\n\
         Restart=no\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n"
    );
}

#[test]
fn unit_reads_back_unchanged() {
    let argv = strings(&["/x/alweice-hub", "run", "--port", "7801"]);
    assert_eq!(parse_unit(&format_unit(&argv)), Some((argv, 7801)));
}

#[test]
fn unit_without_port_uses_default() {
    let argv = strings(&["/x/alweice-hub", "run"]);
    assert_eq!(parse_unit(&format_unit(&argv)), Some((argv, DEFAULT_PORT)));
}

#[test]
fn unit_escapes_special_characters() {
    let argv = strings(&[r#"/home/a b/%h/$HOME/"q"/back\slash/%%/$$"#, "run"]);
    let text = format_unit(&argv);
    assert!(text.contains(r#"%%h/$$HOME/\"q\"/back\\slash/%%%%/$$$$"#));
    assert_eq!(parse_unit(&text).map(|(a, _)| a), Some(argv));
}

#[test]
fn unit_without_exec_start_is_none() {
    assert_eq!(parse_unit("[Unit]\nDescription=x\n"), None);
    assert_eq!(
        parse_unit("[Service]\nExecStart=/usr/bin/alweice-hub run\n"),
        None
    );
}

fn unique_unit() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    format!("alweice-hub-test-{}-{nanos}.service", std::process::id())
}

#[test]
fn systemd_autostart_without_user_instance() {
    let config = tempfile::tempdir().unwrap();
    let a = SystemdAutostart::new(config.path().to_path_buf(), unique_unit());
    assert_eq!(a.mechanism(), "systemd");
    let state = a.query(AutostartItem::Npm).unwrap();
    eprintln!("SystemdAutostart::query on this machine: {state:?}");
    assert!(matches!(
        state,
        AutostartState::Unavailable | AutostartState::NotRegistered
    ));
    if state == AutostartState::Unavailable {
        assert!(matches!(
            a.register(AutostartItem::Npm, &strings(&["/x/alweice-hub", "run"])),
            Err(PlatformError::Unsupported)
        ));
        assert!(!config.path().join("systemd").join("user").exists());
    }
    assert_eq!(
        a.query(AutostartItem::Desktop).unwrap(),
        AutostartState::NotRegistered
    );
    assert!(matches!(
        a.register(AutostartItem::Desktop, &strings(&["x"])),
        Err(PlatformError::Unsupported)
    ));
}

#[test]
fn own_process_is_visible() {
    let p = LinuxProcesses;
    let me = std::process::id();
    let exe = std::env::current_exe().unwrap();
    assert!(p.is_alive(me));
    let started = p.start_time(me).unwrap();
    let now = SystemTime::now();
    assert!(started <= now + Duration::from_secs(1));
    assert!(started >= now - Duration::from_secs(600));
    assert_eq!(p.exe_path(me).unwrap(), exe);
    assert!(p.exe_paths().contains(&exe));
}

fn wait_until_dead(p: &LinuxProcesses, pid: u32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if !p.is_alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[test]
fn kill_force_ends_a_process_before_it_is_reaped() {
    let p = LinuxProcesses;
    let mut child = Command::new("sleep").arg("30").spawn().unwrap();
    let pid = child.id();
    assert!(p.is_alive(pid));
    p.kill_force(pid).unwrap();
    // Not waited for yet: the child is a zombie, which counts as ended.
    let dead = wait_until_dead(&p, pid);
    let start_time_after_kill = p.start_time(pid);
    let _ = child.kill();
    let _ = child.wait();
    assert!(dead);
    assert_eq!(start_time_after_kill, None);
}

/// Above the largest pid_max Linux allows (2^22): a reaped child's pid could already belong to
/// an unrelated process.
const ABSENT_PID: u32 = i32::MAX as u32;

#[test]
fn kill_force_of_a_missing_process_is_ok() {
    let p = LinuxProcesses;
    assert!(!p.is_alive(ABSENT_PID));
    p.kill_force(ABSENT_PID).unwrap();
}

#[test]
fn unit_refuses_what_it_cannot_hold() {
    assert!(fits_unit(&strings(&["/x/alweice-hub", "run", "a$b%c"])));
    assert!(!fits_unit(&strings(&["/x/alweice-hub", "line\nbreak"])));
    assert!(!fits_unit(&strings(&["/home/a$b/alweice-hub", "run"])));
    assert!(!fits_unit(&[]));
}

#[test]
fn kill_force_rejects_group_ids() {
    assert!(LinuxProcesses.kill_force(0).is_err());
    assert!(LinuxProcesses.kill_force(u32::MAX).is_err());
}

#[test]
fn connect_loopback_reaches_a_listener() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    LinuxNet
        .connect_loopback(port, Duration::from_secs(2))
        .unwrap();
}

#[test]
fn connect_loopback_refused_quickly() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let start = Instant::now();
    let err = LinuxNet
        .connect_loopback(port, Duration::from_secs(2))
        .unwrap_err();
    let elapsed = start.elapsed();
    println!(
        "timing: connect_refused {:.3} ms",
        elapsed.as_secs_f64() * 1000.0
    );
    assert_eq!(err.kind(), ErrorKind::ConnectionRefused);
    assert!(elapsed < Duration::from_millis(200), "took {elapsed:?}");
}

/// Kills the spawned process when dropped.
struct Spawned(u32);

impl Drop for Spawned {
    fn drop(&mut self) {
        let _ = LinuxProcesses.kill_force(self.0);
    }
}

#[test]
fn spawn_detached_starts_a_process() {
    let p = LinuxProcesses;
    let pid = p
        .spawn_detached(Path::new("/bin/sleep"), &strings(&["30"]))
        .unwrap();
    let _guard = Spawned(pid);
    assert!(p.is_alive(pid));
    let exe = p.exe_path(pid);
    assert!(
        exe.as_ref().is_some_and(|e| e.ends_with("sleep")),
        "{exe:?}"
    );
}

#[test]
fn spawn_detached_of_a_missing_file_fails() {
    assert!(
        LinuxProcesses
            .spawn_detached(Path::new("/nonexistent/alweice-hub"), &[])
            .is_err()
    );
}

fn dir_with(file: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(file), b"").unwrap();
    dir
}

#[test]
fn find_in_searches_path_entries() {
    let a = dir_with("alweice-hub");
    let b = dir_with("alweice-hub");
    let a_str = a.path().to_string_lossy().into_owned();
    let b_str = b.path().to_string_lossy().into_owned();
    let a_cli = a.path().join("alweice-hub");
    let b_cli = b.path().join("alweice-hub");

    let both = OsString::from(format!("{a_str}:{b_str}"));
    assert_eq!(find_in(&both, &[]), Some(a_cli));

    let a_slash = PathBuf::from(format!("{a_str}/"));
    assert_eq!(
        find_in(&both, std::slice::from_ref(&a_slash)),
        Some(b_cli.clone())
    );
    assert_eq!(find_in(&both, &[a_slash, b.path().to_path_buf()]), None);

    assert_eq!(find_in(OsStr::new(""), &[]), None);

    let missing = OsString::from(format!("{a_str}/does-not-exist:{b_str}"));
    assert_eq!(find_in(&missing, &[]), Some(b_cli.clone()));

    let empty_entries = OsString::from(format!("::{b_str}"));
    assert_eq!(find_in(&empty_entries, &[]), Some(b_cli));
}

#[test]
fn linger_output() {
    assert_eq!(parse_linger("Linger=yes\n"), Some(true));
    assert_eq!(parse_linger("Linger=no\n"), Some(false));
    assert_eq!(parse_linger(""), None);
}

#[test]
fn no_desktop_session_and_names() {
    assert!(!NoDesktop.has_interactive_desktop());
    assert_eq!(LinuxPaths.cli_exe_name(), "alweice-hub");
    assert_eq!(LinuxPaths.background_exe_name(), "alweice-hub");
}

#[test]
fn spawn_detached_reports_a_failed_exec() {
    let dir = tempfile::tempdir().unwrap();
    let not_executable = dir.path().join("alweice-hub");
    std::fs::write(&not_executable, b"#!/bin/sh\n").unwrap();
    assert!(LinuxProcesses.spawn_detached(&not_executable, &[]).is_err());
}

#[test]
fn exe_path_of_self_and_of_a_missing_pid() {
    let p = LinuxProcesses;
    let canon = |path: &std::path::Path| std::fs::canonicalize(path).unwrap();
    let mine = p.exe_path(std::process::id()).unwrap();
    assert_eq!(canon(&mine), canon(&std::env::current_exe().unwrap()));
    assert_eq!(p.exe_path(u32::MAX - 3), None);
}
