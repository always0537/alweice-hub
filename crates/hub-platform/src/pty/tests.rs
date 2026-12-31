use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use super::*;

const STILL_WAITING: Duration = Duration::from_millis(100);
const SOON: Duration = Duration::from_secs(10);

fn open(host: &FakePtyHost) -> (Opened, FakePty) {
    let opened = host
        .open(&Open {
            shell: "cmd",
            cwd: Path::new("/work"),
            cols: 80,
            rows: 24,
            env: &[("NAME", OsStr::new("value"))],
        })
        .unwrap();
    (opened, host.opened().pop().unwrap())
}

fn apart<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> mpsc::Receiver<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(f()));
    rx
}

fn program(pid: u32, name: &str) -> Program {
    Program {
        pid,
        name: name.to_string(),
    }
}

#[test]
fn the_fake_has_two_shells_until_a_test_sets_others() {
    let host = FakePtyHost::default();
    let ids = |host: &FakePtyHost| -> Vec<(&str, String)> {
        host.shells().into_iter().map(|s| (s.id, s.name)).collect()
    };
    assert_eq!(
        ids(&host),
        [
            ("powershell", "PowerShell".to_string()),
            ("cmd", "cmd".to_string())
        ]
    );
    host.clone().set_shells(vec![ShellInfo {
        id: "shell",
        name: "zsh".to_string(),
    }]);
    assert_eq!(ids(&host), [("shell", "zsh".to_string())]);
}

#[test]
fn the_fake_remembers_what_was_opened() {
    let host = FakePtyHost::default();
    let (opened, pty) = open(&host);
    assert_eq!(pty.shell(), "cmd");
    assert_eq!(pty.cwd(), PathBuf::from("/work"));
    assert_eq!(pty.env(), [("NAME".to_string(), OsString::from("value"))]);
    opened.pty.resize(100, 30).unwrap();
    assert_eq!(pty.sizes(), [(80, 24), (100, 30)]);

    open(&host).0.pty.resize(1, 2).unwrap();
    let sizes: Vec<_> = host.opened().iter().map(FakePty::sizes).collect();
    assert_eq!(
        sizes,
        [vec![(80, 24), (100, 30)], vec![(80, 24), (1, 2)]],
        "the oldest comes first"
    );
}

#[test]
fn opening_fails_with_the_reason_of_the_test_or_for_an_unknown_shell() {
    let host = FakePtyHost::default();
    let try_open = |shell| {
        host.open(&Open {
            shell,
            cwd: Path::new("/work"),
            cols: 80,
            rows: 24,
            env: &[],
        })
        .map(|_| ())
    };
    host.fail_open(Some("no more terminals".to_string()));
    assert_eq!(
        try_open("cmd").unwrap_err().to_string(),
        "no more terminals"
    );
    host.fail_open(None);
    assert_eq!(try_open("zsh").unwrap_err().kind(), io::ErrorKind::NotFound);
    assert!(host.opened().is_empty());
    try_open("cmd").unwrap();
}

#[test]
fn the_reader_waits_for_output_and_ends_with_the_shell() {
    for end in [false, true] {
        let host = FakePtyHost::default();
        let (opened, pty) = open(&host);
        let mut reader = opened.reader;
        let first = apart(move || {
            let mut buf = [0; 16];
            let n = reader.read(&mut buf).unwrap();
            (buf[..n].to_vec(), reader)
        });
        assert!(
            first.recv_timeout(STILL_WAITING).is_err(),
            "nothing was printed"
        );
        pty.print(b"one");
        let (bytes, mut reader) = first.recv_timeout(SOON).unwrap();
        assert_eq!(bytes, b"one");

        let rest = apart(move || {
            let mut rest = Vec::new();
            reader.read_to_end(&mut rest).unwrap();
            rest
        });
        pty.print(b"two");
        assert!(
            rest.recv_timeout(STILL_WAITING).is_err(),
            "the shell still runs"
        );
        if end {
            opened.pty.end().unwrap();
        } else {
            pty.exit();
        }
        assert_eq!(rest.recv_timeout(SOON).unwrap(), b"two");
    }
}

#[test]
fn held_writes_wait() {
    let host = FakePtyHost::default();
    let (mut opened, pty) = open(&host);
    opened.writer.write_all(b"a").unwrap();
    pty.hold_writes(true);
    let mut writer = opened.writer;
    let held = apart(move || {
        writer.write_all(b"b").unwrap();
        writer
    });
    assert!(held.recv_timeout(STILL_WAITING).is_err());
    assert_eq!(pty.written(), b"a");
    pty.hold_writes(false);
    let mut writer = held.recv_timeout(SOON).unwrap();
    assert_eq!(pty.written(), b"ab");

    pty.hold_writes(true);
    let held = apart(move || writer.write_all(b"c").is_err());
    opened.pty.end().unwrap();
    assert!(held.recv_timeout(SOON).unwrap(), "the terminal is closed");
    assert_eq!(pty.written(), b"ab");
}

#[test]
fn ending_the_fake_clears_its_programs_unless_it_refuses() {
    let host = FakePtyHost::default();
    let (opened, pty) = open(&host);
    let programs = vec![program(1, "node"), program(2, "ping")];
    pty.set_programs(programs.clone());
    pty.refuse_to_end(true);
    let error = opened.pty.end().unwrap_err().to_string();
    assert_eq!(error, "still running: node, ping");
    assert_eq!(opened.pty.programs().unwrap(), programs);
    let shell = opened.pty.clone();
    let waiting = apart(move || shell.wait().unwrap());
    assert!(waiting.recv_timeout(STILL_WAITING).is_err());

    pty.refuse_to_end(false);
    opened.pty.end().unwrap();
    waiting.recv_timeout(SOON).unwrap();
    assert!(opened.pty.programs().unwrap().is_empty());
    assert!(opened.pty.resize(1, 1).is_err());
    opened.pty.end().unwrap();
    assert_eq!(pty.ends(), 3);
}

#[test]
fn a_shell_that_exits_leaves_its_programs() {
    let host = FakePtyHost::default();
    let (opened, pty) = open(&host);
    pty.set_programs(vec![program(1, "node")]);
    pty.exit();
    opened.pty.wait().unwrap();
    assert_eq!(opened.pty.programs().unwrap(), [program(1, "node")]);
    assert_eq!(pty.ends(), 0);
}

#[test]
fn dropping_the_fake_closes_the_terminal() {
    let host = FakePtyHost::default();
    let (mut opened, _pty) = open(&host);
    drop(opened.pty);
    assert_eq!(opened.reader.read(&mut [0; 8]).unwrap(), 0);
    assert!(opened.writer.write_all(b"a").is_err());
}

const HELPER_ENV: &str = "HUB_TEST_HELPER";

#[cfg(windows)]
const SHELL: &str = "cmd";
#[cfg(unix)]
const SHELL: &str = "shell";

#[cfg(windows)]
fn children_of(parent: u32) -> Vec<u32> {
    let all = crate::win_pty::all_processes().unwrap().into_iter();
    all.filter(|(_, (of, _))| *of == parent)
        .map(|(pid, _)| pid)
        .collect()
}

#[cfg(unix)]
fn children_of(parent: u32) -> Vec<u32> {
    let is_child = |pid: &u32| {
        crate::unix_manage::stat(*pid)
            .is_some_and(|(_, fields)| fields[1].parse::<u32>() == Ok(parent))
    };
    std::fs::read_dir("/proc")
        .unwrap()
        .filter_map(|entry| entry.unwrap().file_name().to_str()?.parse().ok())
        .filter(is_child)
        .collect()
}

#[test]
fn a_shell_that_cannot_open_is_an_error() {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "pty::tests::helper_cannot_open",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(HELPER_ENV, "cannot-open")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{output:?}");
    assert!(stdout.contains("no process left"), "{stdout}");
}

#[test]
fn helper_cannot_open() {
    if std::env::var(HELPER_ENV).as_deref() != Ok("cannot-open") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, "").unwrap();
    let before = children_of(std::process::id());
    let error = |shell: &str, cwd: &Path, cols: u16, env: &[(&str, &OsStr)]| {
        let open = Open {
            shell,
            cwd,
            cols,
            rows: 24,
            env,
        };
        Os.open(&open).map(|_| ()).unwrap_err().kind()
    };
    use io::ErrorKind::{InvalidInput, NotADirectory, NotFound};
    let missing = dir.path().join("missing");
    assert_eq!(error(SHELL, &missing, 80, &[]), NotFound);
    assert_eq!(error(SHELL, &file, 80, &[]), NotADirectory);
    assert_eq!(error("no-such-shell", dir.path(), 80, &[]), NotFound);
    assert_eq!(error(SHELL, dir.path(), 0, &[]), InvalidInput);
    let broken = [("HUB_PTY_VALUE", OsStr::new("a\0b"))];
    assert_eq!(error(SHELL, dir.path(), 80, &broken), InvalidInput);
    assert_eq!(children_of(std::process::id()), before);
    println!("no process left");
}
