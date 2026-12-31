use std::sync::Weak;

use super::*;

fn running(pid: u32, parent: u32, started: Option<u64>, window: bool) -> Running {
    Running {
        pid,
        parent,
        name: format!("{pid}.exe"),
        started,
        window,
        waits: false,
    }
}

fn listed(all: Vec<Running>) -> Vec<u32> {
    programs_of(sort_out(all), |r| !r.waits)
        .iter()
        .map(|p| p.pid)
        .collect()
}

#[test]
fn a_bash_that_waits_for_a_windows_program_is_only_ended() {
    let bash = |pid, parent| Running {
        name: "bash.exe".to_string(),
        ..running(pid, parent, Some(u64::from(pid)), false)
    };
    let all = vec![
        bash(10, 1),
        bash(11, 10),
        running(12, 11, Some(12), false),
        bash(13, 10),
        running(14, 13, Some(14), true),
        bash(20, 1),
    ];
    assert_eq!(listed(all.clone()), [10, 12, 20]);
    let ended: Vec<u32> = sort_out(all).iter().map(|r| r.pid).collect();
    assert_eq!(ended, [10, 11, 12, 13, 20]);
}

#[test]
fn window_programs_go_with_everything_they_started() {
    let all = vec![
        running(10, 1, Some(5), true),
        running(11, 10, Some(6), false),
        running(12, 11, Some(7), false),
        running(20, 1, Some(5), false),
        running(21, 20, Some(6), false),
        running(22, 21, Some(7), true),
    ];
    assert_eq!(listed(all), [20, 21]);
}

#[test]
fn a_parent_started_after_its_child_is_another_process() {
    let all = vec![
        running(10, 1, Some(9), true),
        running(11, 10, Some(6), false),
    ];
    assert_eq!(listed(all), [11]);
}

#[test]
fn programs_that_cannot_be_opened_are_listed_unless_a_window_program_started_them() {
    let all = vec![
        running(10, 1, Some(5), true),
        running(11, 10, None, false),
        running(20, 1, None, false),
        running(30, 31, None, false),
        running(31, 30, None, false),
    ];
    assert_eq!(listed(all), [20, 30, 31]);
}

#[test]
fn bash_is_found_from_any_git_of_git_for_windows() {
    let dir = tempfile::tempdir().unwrap();
    let git = dir.path().join("Git");
    let bash = git.join(r"usr\bin\bash.exe");
    std::fs::create_dir_all(bash.parent().unwrap()).unwrap();
    std::fs::write(&bash, "").unwrap();
    for place in [r"cmd\git.exe", r"bin\git.exe", r"mingw64\bin\git.exe"] {
        assert_eq!(bash_of_git(&git.join(place)), Some(bash.clone()), "{place}");
    }
    assert_eq!(bash_of_git(&dir.path().join(r"shims\git.exe")), None);
}

#[test]
fn the_environment_of_a_shell_has_every_variable_once() {
    let shell = Shell {
        id: "x",
        name: "x",
        exe: PathBuf::new(),
        args: &[],
        env: &[("HUB_PTY_A", "shell"), ("HUB_PTY_B", "shell")],
    };
    let block = environment(&shell, &[("hub_pty_a", OsStr::new("caller"))]).unwrap();
    let text = String::from_utf16_lossy(&block);
    let ours: Vec<&str> = text
        .split('\0')
        .filter(|v| v.to_ascii_uppercase().starts_with("HUB_PTY_"))
        .collect();
    assert_eq!(ours, ["hub_pty_a=caller", "HUB_PTY_B=shell"]);
    for (name, value) in [("A=B", "c"), ("", "c"), ("A", "b\0C=d")] {
        let error = environment(&shell, &[(name, OsStr::new(value))]).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{name:?}");
    }
}

#[test]
fn only_a_window_executable_is_a_window_program() {
    let system = system_cmd().unwrap();
    assert!(!is_window_program(&system));
    assert!(is_window_program(&system.with_file_name("notepad.exe")));
    let dir = tempfile::tempdir().unwrap();
    let short = dir.path().join("short.exe");
    std::fs::write(&short, "MZ").unwrap();
    assert!(!is_window_program(&short));
    assert!(!is_window_program(&dir.path().join("missing.exe")));
}

struct LooksAtItsLock {
    lock: Weak<Mutex<Option<LooksAtItsLock>>>,
    was_free: Arc<AtomicBool>,
}

impl Drop for LooksAtItsLock {
    fn drop(&mut self) {
        let is_free = self.lock.upgrade().is_some_and(|l| l.try_lock().is_ok());
        self.was_free.store(is_free, Ordering::SeqCst);
    }
}

#[test]
fn a_resize_does_not_wait_for_a_console_that_closes() {
    let was_free = Arc::<AtomicBool>::default();
    let held = Arc::new(Mutex::new(None));
    *held.lock().unwrap() = Some(LooksAtItsLock {
        lock: Arc::downgrade(&held),
        was_free: was_free.clone(),
    });
    drop_unlocked(&held);
    assert!(was_free.load(Ordering::SeqCst));
    assert!(held.lock().unwrap().is_none());
}
