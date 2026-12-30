mod common;

use std::io::{self, Read};
use std::sync::Arc;

use common::*;
use hub_platform::pty::{Open, Opened, PtyHost};
use hub_terminals::Hooks;
use serde_json::{Value, json};

const BUSY: &str = "Programs are still running in this terminal.";
const GONE: &str = "That terminal no longer exists.";

fn program(pid: u32, name: &str) -> Program {
    Program {
        pid,
        name: name.to_string(),
    }
}

fn delete(c: &TestCore, path: &str) -> Resp {
    browser(c, &c.cookie, "DELETE", path, None)
}

fn wait_for_end(c: &TestCore, id: &str) -> Value {
    wait_until("the end", || c.find(id)["state"] == "ended");
    c.find(id)
}

fn reason_kept(c: &TestCore, id: &str) -> Option<String> {
    let sql = "SELECT end_reason FROM terminals WHERE id = ?1";
    c.db().query_row(sql, [id], |row| row.get(0)).unwrap()
}

#[test]
fn a_shell_that_exits_ends_what_it_left() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let shell = c.shell(0);
    shell.set_programs(vec![program(7, "server.exe")]);
    shell.exit();
    let ended = wait_for_end(&c, id(&terminal));
    assert_eq!(shell.ends(), 1);
    assert_eq!(ended["endReason"], "exit");
    assert_eq!(ended["busy"], false);
    assert_eq!(ended["owner"], json!(null));
    wait_until("the reason in the database", || {
        reason_kept(&c, id(&terminal)).as_deref() == Some("exit")
    });
    let r = c.ask(
        "POST",
        &format!("{}/take-over", path_of(&terminal)),
        json!({}),
    );
    assert_error(&r, 409, "TERMINAL_ENDED", "This terminal has ended.");
}

struct BrokenOutput(FakePtyHost);

struct Broken;

impl Read for Broken {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("cut off"))
    }
}

impl PtyHost for BrokenOutput {
    fn shells(&self) -> Vec<ShellInfo> {
        self.0.shells()
    }

    fn open(&self, o: &Open) -> io::Result<Opened> {
        Ok(Opened {
            reader: Box::new(Broken),
            ..self.0.open(o)?
        })
    }
}

#[test]
fn a_shell_whose_output_cannot_be_read_is_ended() {
    let pty = FakePtyHost::default();
    let host = Arc::new(BrokenOutput(pty.clone()));
    let c = start_with(pty, host, Hooks::default());
    let terminal = c.create(&c.work("work"));
    let ended = wait_for_end(&c, id(&terminal));
    assert_eq!(ended["endReason"], "exit");
    assert_eq!(c.shell(0).ends(), 1);
    assert!(c.log().contains("cut off"), "{}", c.log());
}

#[test]
fn an_ended_terminal_starts_again() {
    let c = start();
    let work = c.work("work");
    let terminal = c.create(&work);
    let path = path_of(&terminal);
    for body in [json!({ "name": "dev" }), json!({ "pinned": true })] {
        assert_eq!(c.ask("PATCH", &path, body).status, 200);
    }
    let start = format!("{path}/start");
    let r = c.ask("POST", &start, json!({}));
    let running = "This terminal is already running.";
    assert_error(&r, 409, "TERMINAL_RUNNING", running);
    c.create(&c.work("other"));
    c.shell(0).print(b"before");
    c.shell(0).exit();
    let ended = wait_for_end(&c, id(&terminal));

    std::fs::remove_dir(&work).unwrap();
    let r = c.ask("POST", &start, json!({}));
    assert_error(&r, 400, "FOLDER_NOT_FOUND", "That folder doesn't exist.");
    c.work("work");
    c.pty.fail_open(Some("no room".to_string()));
    let r = c.ask("POST", &start, json!({}));
    let message = "Couldn't start the shell: no room";
    assert_error(&r, 422, "TERMINAL_START_FAILED", message);
    let still = c.find(id(&terminal));
    assert_eq!(
        (&still["state"], &still["endReason"]),
        (&ended["state"], &json!("exit"))
    );
    c.pty.fail_open(None);

    let answers = std::thread::scope(|s| {
        let ask = || c.ask("POST", &start, json!({}));
        let both = [s.spawn(ask), s.spawn(ask)];
        both.map(|asked| asked.join().unwrap())
    });
    let (won, lost): (Vec<_>, Vec<_>) = answers.iter().partition(|r| r.status == 200);
    assert_eq!((won.len(), lost.len()), (1, 1));
    assert_error(lost[0], 409, "TERMINAL_RUNNING", running);
    let again = won[0].json();
    for field in ["id", "cwd", "shell", "createdAt", "pinnedAt"] {
        assert_eq!(again[field], still[field], "{field}");
    }
    assert_eq!(again["name"], "dev");
    assert_eq!(
        (&again["state"], &again["endReason"], &again["owner"]),
        (&json!("running"), &json!(null), &json!("self"))
    );
    assert_eq!(c.pty.opened().len(), 3);
    assert_eq!(reason_kept(&c, id(&terminal)), None);
    let folders = c.read("/api/terminals/options")["folders"].take();
    assert_eq!(folders[0]["path"], json!(work));
    let screen = c.terminals().screen(id(&terminal)).unwrap();
    let shown = String::from_utf8(screen.lock().unwrap().snapshot()).unwrap();
    assert!(!shown.contains("before"), "{shown:?}");

    let r = c.ask("POST", "/api/terminals/nope/start", json!({}));
    assert_error(&r, 404, "TERMINAL_NOT_FOUND", GONE);
}

#[test]
fn a_busy_terminal_is_asked_about_first() {
    let c = start();
    let work = c.work("work");
    let idle = c.create(&work);
    let r = delete(&c, &path_of(&idle));
    assert_eq!((r.status, r.body.as_str()), (204, ""));
    assert_eq!(c.shell(0).ends(), 1);
    assert_eq!(c.list(), Vec::<Value>::new());
    let r = delete(&c, &path_of(&idle));
    assert_error(&r, 404, "TERMINAL_NOT_FOUND", GONE);

    let busy = c.create(&work);
    c.shell(1).set_programs(vec![program(7, "node.exe")]);
    let r = delete(&c, &path_of(&busy));
    assert_error(&r, 409, "TERMINAL_BUSY", BUSY);
    assert_eq!(r.json()["error"]["programs"], json!(["node.exe"]));
    assert_eq!(c.shell(1).ends(), 0);
    assert_eq!(c.find(id(&busy))["state"], "running");
    let r = delete(&c, &format!("{}?force=1", path_of(&busy)));
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(c.shell(1).ends(), 1);

    let ended = c.create(&work);
    c.shell(2).exit();
    wait_for_end(&c, id(&ended));
    assert_eq!(delete(&c, &path_of(&ended)).status, 204);

    let r = from_a_hub(&c, "POST", TERMINALS, "", new(&work));
    assert_eq!(r.status, 201, "{}", r.body);
    assert_eq!(delete(&c, &path_of(&r.json())).status, 204);
    assert_eq!(c.list(), Vec::<Value>::new());
    let count = "SELECT COUNT(*) FROM terminals";
    let kept: i64 = c.db().query_row(count, [], |row| row.get(0)).unwrap();
    assert_eq!(kept, 0);
}

#[test]
fn a_terminal_that_cannot_end_stays() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    let path = path_of(&terminal);
    let forced = format!("{path}?force=1");
    let shell = c.shell(0);
    let programs = ["node.exe", "python.exe"];
    shell.set_programs(vec![program(7, programs[0]), program(8, programs[1])]);
    shell.refuse_to_end(true);
    let is_refused = || {
        let r = delete(&c, &forced);
        let message = "Couldn't end: node.exe, python.exe.";
        assert_error(&r, 500, "TERMINAL_END_FAILED", message);
        assert_eq!(r.json()["error"]["programs"], json!(programs));
    };
    is_refused();
    assert_eq!(c.find(id(&terminal)), terminal);

    shell.exit();
    let ended = wait_for_end(&c, id(&terminal));
    assert_eq!(ended["endReason"], "exit");
    let r = delete(&c, &path);
    assert_error(&r, 409, "TERMINAL_BUSY", BUSY);
    is_refused();
    assert_eq!(c.find(id(&terminal)), ended);

    let r = c.ask("POST", &format!("{path}/start"), json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    is_refused();

    shell.refuse_to_end(false);
    assert_eq!(delete(&c, &forced).status, 204);
    assert_eq!(c.list(), Vec::<Value>::new());
}

#[test]
fn a_shell_that_cannot_end_is_named() {
    let c = start();
    let terminal = c.create(&c.work("work"));
    c.shell(0).refuse_to_end(true);
    let r = delete(&c, &path_of(&terminal));
    let message = "Couldn't end: powershell.";
    assert_error(&r, 500, "TERMINAL_END_FAILED", message);
}
