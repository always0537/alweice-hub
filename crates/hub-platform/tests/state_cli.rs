//! The fake CLI with a state, run for real.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use hub_platform::testing::{Change, NO_RULE, StateRule, read_runs, write_state_cli};

fn run(cli: &Path, args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(cli)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A run that reads no stdin may be over before this is written.
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    child.wait_with_output().unwrap()
}

fn stdout(out: &Output) -> &str {
    std::str::from_utf8(&out.stdout).unwrap()
}

#[test]
fn what_a_run_changes_the_next_one_sees() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    std::fs::create_dir_all(at("store/skills")).unwrap();
    std::fs::write(at("store/skills/a.md"), "new").unwrap();
    std::fs::create_dir_all(at("copy")).unwrap();
    std::fs::write(at("copy/stale.md"), "old").unwrap();

    let on = at("it's state/on");
    let listed = "[\n  {\n    \"path\": \"C:\\\\x\",\n    \"mark\": \"✔ 中文\"\n  }\n]\n";
    let rules = [
        StateRule {
            exists: vec![on.clone()],
            stdout: listed.into(),
            ..StateRule::args(&["list", "--json"])
        },
        StateRule {
            missing: vec![on.clone()],
            stdout: "[]".into(),
            ..StateRule::args(&["list", "--json"])
        },
        StateRule {
            changes: vec![
                Change::Write(on.clone(), "yes".into()),
                Change::Copy {
                    from: at("store"),
                    to: at("copy"),
                },
            ],
            ..StateRule::args(&["add"])
        },
        StateRule {
            changes: vec![Change::Remove(on.clone()), Change::Remove(at("copy"))],
            stderr: "gone\n".into(),
            exit_code: 1,
            ..StateRule::args(&["remove"])
        },
    ];
    let cli = write_state_cli(dir.path(), "agent", &rules).unwrap();
    assert_eq!(stdout(&run(&cli, &["list", "--json"], "")), "[]");

    let out = run(&cli, &["add"], "");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(std::fs::read_to_string(&on).unwrap(), "yes");
    assert_eq!(std::fs::read(at("copy/skills/a.md")).unwrap(), b"new");
    assert!(!at("copy/stale.md").exists());
    assert_eq!(stdout(&run(&cli, &["list", "--json"], "")), listed);

    let out = run(&cli, &["remove"], "");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stderr, b"gone\n");
    assert!(!on.exists() && !at("copy").exists());

    let out = run(&cli, &["list"], "");
    assert_eq!(out.status.code(), Some(NO_RULE), "{out:?}");
}

#[test]
fn every_run_is_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let on = dir.path().join("on");
    let rules = [
        StateRule {
            reads_stdin: true,
            ..StateRule::args(&["server"])
        },
        StateRule {
            changes: vec![Change::Write(on.clone(), String::new())],
            stdout: "{\"id\":{{id}}}\n".into(),
            ..StateRule::line(&["\"write\"", "true"])
        },
        StateRule {
            exists: vec![on.clone()],
            stdout: "{\"id\":{{id}},\"on\":true}\n".into(),
            ..StateRule::line(&["\"read\""])
        },
        StateRule::args(&[]),
    ];
    let cli = write_state_cli(dir.path(), "agent", &rules).unwrap();
    assert!(read_runs(&cli).unwrap().is_empty());

    let sent = [
        r#"{"id":1,"m":"read"}"#,
        r#"{"id":2,"m":"write","v":false}"#,
        r#"{"id":3,"m":"write","v":true}"#,
        r#"{"id":4,"m":"read"}"#,
    ];
    let out = run(&cli, &["server"], &(sent.join("\n") + "\n"));
    assert!(out.status.success(), "{out:?}");
    assert_eq!(stdout(&out), "{\"id\":3}\n{\"id\":4,\"on\":true}\n");
    assert!(run(&cli, &[], "").status.success());

    let runs = read_runs(&cli).unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].args, ["server"]);
    assert_eq!(runs[0].stdin, sent);
    assert!(runs[1].args.is_empty() && runs[1].stdin.is_empty());
    assert!(!runs[1].env.is_empty() && runs[1].cwd.is_absolute());
}
