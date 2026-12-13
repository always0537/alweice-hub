//! The recording fake CLI, run for real.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use hub_platform::testing::{CliScript, read_recording, write_failing_cli, write_recording_cli};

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
