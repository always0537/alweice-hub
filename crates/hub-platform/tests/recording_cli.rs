//! The recording fake CLI, run for real.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use hub_platform::testing::{
    CliScript, WAIT_FAILED, read_recording, write_failing_cli, write_recording_cli,
    write_recording_cli_waiting,
};

/// Runs `cli` with `args`, writes `stdin` to it, closes stdin and waits.
fn run(cli: &PathBuf, args: &[&str], stdin: &[&str], setup: impl FnOnce(&mut Command)) -> Output {
    let mut cmd = Command::new(cli);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    setup(&mut cmd);
    let mut child = cmd.spawn().unwrap();
    {
        let mut pipe = child.stdin.take().unwrap();
        for line in stdin {
            pipe.write_all(line.as_bytes()).unwrap();
            pipe.write_all(b"\n").unwrap();
        }
    }
    child.wait_with_output().unwrap()
}

/// stdout's lines, each without its line end.
fn lines(out: &Output) -> Vec<String> {
    String::from_utf8(out.stdout.clone())
        .unwrap()
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect()
}

#[test]
fn recording_cli_records_args_env_cwd() {
    let dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    std::fs::write(work.path().join("cwd-marker"), "").unwrap();
    let cli = write_recording_cli(dir.path(), "agent", &CliScript::default()).unwrap();
    assert_eq!(
        read_recording(&cli).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    let out = run(&cli, &["acp", "--flag", "x"], &[], |cmd| {
        cmd.env("HUB_REC_TEST", "1").current_dir(work.path());
    });
    assert!(out.status.success(), "{out:?}");
    let rec = read_recording(&cli).unwrap();
    assert_eq!(rec.args, ["acp", "--flag", "x"]);
    assert_eq!(rec.env.get("HUB_REC_TEST").map(String::as_str), Some("1"));
    assert!(rec.cwd.join("cwd-marker").is_file(), "cwd {:?}", rec.cwd);
    assert_ne!(rec.pid, 0);
    assert!(rec.stdin.is_empty());
}

#[test]
fn recording_cli_follows_script() {
    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        stdout: vec!["{\"first\":1}".into(), "{\"second\":2}".into()],
        stderr: vec![],
        replies: vec![("\"ping\"".into(), vec!["{\"pong\":true}".into()])],
        exit_code: 3,
        ..CliScript::default()
    };
    let cli = write_recording_cli(dir.path(), "agent", &script).unwrap();
    let sent = ["{\"m\":\"ping\"}", "{\"m\":\"other\"}"];
    let out = run(&cli, &[], &sent, |_| {});
    assert_eq!(
        lines(&out),
        ["{\"first\":1}", "{\"second\":2}", "{\"pong\":true}"]
    );
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(read_recording(&cli).unwrap().stdin, sent);
}

#[test]
fn recording_cli_fills_fields_from_the_line() {
    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        replies: vec![(
            "\"initialize\"".into(),
            vec!["{\"id\":{{id}},\"rid\":{{request_id}}}".into()],
        )],
        ..CliScript::default()
    };
    let cli = write_recording_cli(dir.path(), "agent", &script).unwrap();
    let out = run(
        &cli,
        &[],
        &[
            r#"{"jsonrpc":"2.0","id":7,"method":"initialize"}"#,
            r#"{"request_id":"req_1","request":"initialize"}"#,
        ],
        |_| {},
    );
    let got: Vec<serde_json::Value> = lines(&out)
        .iter()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        got,
        [
            serde_json::json!({"id": 7, "rid": null}),
            serde_json::json!({"id": null, "rid": "req_1"}),
        ]
    );
}

#[test]
fn recording_cli_keeps_text_as_is() {
    let dir = tempfile::tempdir().unwrap();
    let line = r#"{"t":"中文 'q' $x %p%"}"#;
    let script = CliScript {
        stdout: vec![line.into()],
        ..CliScript::default()
    };
    let cli = write_recording_cli(dir.path(), "agent", &script).unwrap();
    let out = run(&cli, &[], &[], |_| {});
    let first = out.stdout.split(|&b| b == b'\n').next().unwrap();
    let first = first.strip_suffix(b"\r").unwrap_or(first);
    assert_eq!(first, line.as_bytes());
    let value: serde_json::Value = serde_json::from_slice(first).unwrap();
    assert_eq!(value["t"], "中文 'q' $x %p%");
}

#[test]
fn recording_cli_can_start_a_grandchild_and_outlive_stdin() {
    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        grandchild: true,
        stay_after_eof: true,
        ..CliScript::default()
    };
    let cli = write_recording_cli(dir.path(), "agent", &script).unwrap();
    let mut child = Command::new(&cli)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let platform = hub_platform::native();

    // The grandchild's pid is recorded once it has started.
    let started = Instant::now();
    let rec = loop {
        if let Ok(rec) = read_recording(&cli)
            && rec.grandchild_pid.is_some()
        {
            break rec;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "no grandchild");
        std::thread::sleep(Duration::from_millis(50));
    };
    let grandchild = rec.grandchild_pid.unwrap();
    assert_ne!(grandchild, rec.pid);
    assert!(platform.is_alive(grandchild));

    // The end of stdin does not end it.
    drop(child.stdin.take());
    std::thread::sleep(Duration::from_secs(1));
    assert!(platform.is_alive(rec.pid));
    assert!(platform.is_alive(grandchild));

    for pid in [grandchild, rec.pid] {
        platform.terminate(pid).unwrap();
    }
    child.wait().unwrap();
}

#[test]
fn failing_cli_prints_its_line_and_exits() {
    let dir = tempfile::tempdir().unwrap();
    let line = "fatal: detected dubious ownership in repository at C:/x (it's 1.0_a-b, c)";
    let cli = write_failing_cli(dir.path(), "git", line, 128).unwrap();
    let out = run(&cli, &["-C", "x", "rev-parse"], &[], |_| {});
    assert_eq!(out.status.code(), Some(128), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(stderr.trim_end_matches('\n').trim_end_matches('\r'), line);
    assert!(read_recording(&cli).is_err());

    for bad in ["", "100%", "a & b", "a > b", "a\nb", "\"a\""] {
        let err = write_failing_cli(dir.path(), "bad", bad, 1).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput, "{bad:?}");
    }
}

/// How long a test waits for something a fake CLI does (PowerShell can take seconds to start).
const WAIT: Duration = Duration::from_secs(30);

/// A fake CLI that runs, with everything it has printed so far.
struct Running {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    stdout: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    stderr: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
}

fn collect(
    mut pipe: impl std::io::Read + Send + 'static,
) -> std::sync::Arc<std::sync::Mutex<Vec<u8>>> {
    let kept = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let into = std::sync::Arc::clone(&kept);
    std::thread::spawn(move || {
        let mut chunk = [0u8; 4096];
        while let Ok(n) = pipe.read(&mut chunk)
            && n > 0
        {
            into.lock().unwrap().extend_from_slice(&chunk[..n]);
        }
    });
    kept
}

impl Running {
    fn start(cli: &PathBuf) -> Running {
        let mut child = Command::new(cli)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Running {
            stdin: child.stdin.take(),
            stdout: collect(child.stdout.take().unwrap()),
            stderr: collect(child.stderr.take().unwrap()),
            child,
        }
    }

    fn send(&mut self, line: &str) {
        let pipe = self.stdin.as_mut().unwrap();
        pipe.write_all(format!("{line}\n").as_bytes()).unwrap();
    }

    fn out(&self) -> String {
        String::from_utf8(self.stdout.lock().unwrap().clone()).unwrap()
    }

    fn err(&self) -> String {
        String::from_utf8(self.stderr.lock().unwrap().clone()).unwrap()
    }

    /// The exit code; fails when it does not exit in time.
    fn exit_code(&mut self) -> Option<i32> {
        let started = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code();
            }
            assert!(started.elapsed() < WAIT, "still runs");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Waits until `now` gives `expected`.
fn until(expected: &str, now: impl Fn() -> String) {
    let started = Instant::now();
    while now() != expected {
        assert!(started.elapsed() < WAIT, "{:?} is not {expected:?}", now());
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn recording_cli_prompts_without_a_line_end() {
    let dir = tempfile::tempdir().unwrap();
    let link = "\u{1b}]8;;https://example.com/a?b=c\u{7}it's here…\u{1b}]8;;\u{7}";
    let script = CliScript {
        stdout: vec![link.into()],
        prompt: "Paste code > ".into(),
        ..CliScript::default()
    };
    let cli = write_recording_cli(dir.path(), "agent", &script).unwrap();
    let mut running = Running::start(&cli);
    // It waits for stdin now, so the prompt came without a line end after it.
    until(&format!("{link}\nPaste code > "), || running.out());
    assert!(running.child.try_wait().unwrap().is_none());
    running.stdin = None;
    assert_eq!(running.exit_code(), Some(0));
}

#[test]
fn recording_cli_exits_on_a_line() {
    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        replies: vec![("bad".into(), vec!["out".into()])],
        err_replies: vec![
            ("half".into(), vec!["not all of it".into()]),
            (
                "bad".into(),
                vec!["refused {{id}}".into(), "it's over".into()],
            ),
        ],
        exits: vec![("bad".into(), 4), ("bad code".into(), 5)],
        ..CliScript::default()
    };
    let cli = write_recording_cli(dir.path(), "agent", &script).unwrap();
    let mut running = Running::start(&cli);
    running.send("half a code");
    until("not all of it\n", || running.err());
    assert!(running.child.try_wait().unwrap().is_none());
    running.send("bad code");
    assert_eq!(running.exit_code(), Some(4));
    until("not all of it\nrefused null\nit's over\n", || running.err());
    until("out\n", || running.out());
    assert_eq!(
        read_recording(&cli).unwrap().stdin,
        ["half a code", "bad code"]
    );
}

#[test]
fn recording_cli_waits_for_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = (dir.path().join("it's one"), dir.path().join("two"));
    let script = CliScript {
        stdout: vec!["before".into(), "held one".into(), "after".into()],
        replies: vec![("go".into(), vec!["reply".into(), "held {{id}}".into()])],
        waits: vec![
            ("held one".into(), first.clone()),
            ("held {{id}}".into(), second.clone()),
        ],
        ..CliScript::default()
    };
    let cli = write_recording_cli(dir.path(), "agent", &script).unwrap();
    let mut running = Running::start(&cli);
    until("before\n", || running.out());
    // That it holds the line back shows only as nothing coming; one that did not wait would
    // print the next line at once.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(running.out(), "before\n");
    std::fs::write(&first, "").unwrap();
    until("before\nheld one\nafter\n", || running.out());

    running.send("go");
    until("before\nheld one\nafter\nreply\n", || running.out());
    std::fs::write(&second, "").unwrap();
    until("before\nheld one\nafter\nreply\nheld null\n", || {
        running.out()
    });
    // Both files are there now: nothing is waited for.
    running.send("go");
    until(
        "before\nheld one\nafter\nreply\nheld null\nreply\nheld null\n",
        || running.out(),
    );
    running.stdin = None;
    assert_eq!(running.exit_code(), Some(0));

    let script = CliScript {
        stdout: vec!["before".into()],
        stderr: vec!["never".into()],
        waits: vec![("never".into(), dir.path().join("missing"))],
        ..CliScript::default()
    };
    let limit = Duration::from_millis(300);
    let cli = write_recording_cli_waiting(dir.path(), "waits", &script, limit).unwrap();
    let mut running = Running::start(&cli);
    assert_eq!(running.exit_code(), Some(WAIT_FAILED));
    until("before\n", || running.out());
    assert_eq!(running.err(), "");
}
