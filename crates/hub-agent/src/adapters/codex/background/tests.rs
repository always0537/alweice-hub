//! Codex's background work, from notifications Codex 0.149.1 sent
//! (`tests/fixtures/codex/background_*.jsonl`) and a few written by hand in the same shapes.

use std::path::Path;

use serde_json::{Value, json};

use super::Tracker;
use crate::session::{BackgroundItem, BackgroundKind};

fn fixture(name: &str) -> Vec<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/codex")
        .join(name);
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Feeds notifications to a `Tracker` the way the live session does: `turn/*` of the main
/// conversation (the thread of the first `turn/started`) to `turn_*`, of any other thread to
/// `child_turn_*`; items to `item_*`. The k-th notification fed (from 1) happens at `1000 * k`.
struct Feed {
    tracker: Tracker,
    main: Option<String>,
    fed: i64,
}

impl Feed {
    fn new() -> Self {
        Feed {
            tracker: Tracker::default(),
            main: None,
            fed: 0,
        }
    }

    /// When the next notification will be fed.
    fn next_ms(&self) -> i64 {
        1000 * (self.fed + 1)
    }

    /// Feeds one notification; what the `Tracker` method returned, `None` for `turn_started`.
    fn feed(&mut self, msg: &Value) -> Option<bool> {
        self.fed += 1;
        let now_ms = 1000 * self.fed;
        let params = &msg["params"];
        let thread_id = params["threadId"].as_str().unwrap();
        let method = msg["method"].as_str().unwrap();
        if method == "turn/started" && self.main.is_none() {
            self.main = Some(thread_id.to_string());
        }
        let main = self.main.as_deref() == Some(thread_id);
        let turn_id = params["turn"]["id"].as_str();
        match method {
            "turn/started" if main => {
                self.tracker.turn_started(turn_id.unwrap());
                None
            }
            "turn/started" => Some(self.tracker.child_turn_started(
                thread_id,
                turn_id.unwrap(),
                now_ms,
            )),
            "turn/completed" if main => Some(self.tracker.turn_completed(turn_id.unwrap())),
            "turn/completed" => Some(self.tracker.child_turn_completed(thread_id)),
            "item/started" => Some(self.tracker.item_started(
                thread_id,
                params["turnId"].as_str().unwrap(),
                &params["item"],
                now_ms,
            )),
            "item/completed" => Some(self.tracker.item_completed(thread_id, &params["item"])),
            other => panic!("{other}"),
        }
    }

    fn feed_all(&mut self, msgs: &[Value]) -> Vec<Option<bool>> {
        msgs.iter().map(|msg| self.feed(msg)).collect()
    }

    fn items(&self) -> Vec<BackgroundItem> {
        self.tracker.items()
    }
}

fn shell(id: &str, description: &str, started_at: i64) -> BackgroundItem {
    BackgroundItem {
        id: id.to_string(),
        kind: BackgroundKind::Shell,
        description: description.to_string(),
        started_at: Some(started_at),
        stoppable: true,
    }
}

const PING_T: &str = "exec-0cee1e35-f5f1-4c60-a52d-bd18b939a943";

#[test]
fn command_left_running_is_background() {
    let msgs = fixture("background_ping_t.jsonl");
    let mut feed = Feed::new();
    feed.feed(&msgs[0]);
    let ping_started = feed.next_ms();
    assert_eq!(feed.feed(&msgs[1]), Some(false));
    assert_eq!(feed.items(), []);

    assert_eq!(feed.feed(&msgs[2]), Some(true));
    assert_eq!(
        feed.items(),
        [shell(PING_T, "ping -t 127.0.0.1", ping_started)]
    );
    assert_eq!(feed.tracker.process_id(PING_T).as_deref(), Some("6824"));

    // Terminated: `status` is `failed`.
    assert_eq!(feed.feed(&msgs[3]), Some(true));
    assert_eq!(feed.items(), []);

    // The second turn's `ping -n 5` completes within the turn.
    assert_eq!(
        feed.feed_all(&msgs[4..8]),
        [None, Some(false), Some(false), Some(false)]
    );
    assert_eq!(feed.items(), []);
}

#[test]
fn command_finishing_later_leaves() {
    let msgs = fixture("background_finish.jsonl");
    let mut feed = Feed::new();
    feed.feed_all(&msgs[0..2]);
    assert_eq!(feed.feed(&msgs[2]), Some(true));
    assert_eq!(
        feed.items(),
        [shell(
            "exec-1b07b9c1-8fc1-47e6-82f9-8239b3b4652c",
            "ping -n 20 127.0.0.1",
            2000
        )]
    );

    // Completes while the main conversation is idle, with the old turn's `turnId`.
    assert_eq!(feed.feed(&msgs[3]), Some(true));
    assert_eq!(feed.items(), []);

    assert_eq!(feed.feed_all(&msgs[4..6]), [None, Some(false)]);
    assert_eq!(feed.items(), []);
}

#[test]
fn stopping_commands_are_not_background() {
    let msgs = fixture("background_interrupt.jsonl");
    let main = msgs[0]["params"]["threadId"].as_str().unwrap();
    let turn = msgs[0]["params"]["turn"]["id"].as_str().unwrap();
    let ping = "exec-cbcd38d6-0aff-47cc-b5d0-ce5f5102095d";
    let mut feed = Feed::new();
    feed.feed_all(&msgs[0..2]);
    assert_eq!(feed.tracker.mark_stopping(main, turn), [ping]);
    assert_eq!(feed.tracker.mark_stopping(main, turn), Vec::<String>::new());

    // `interrupted`.
    assert_eq!(feed.feed(&msgs[2]), Some(false));
    assert_eq!(feed.items(), []);

    // Terminating it did not work.
    assert!(feed.tracker.stop_failed(ping));
    assert_eq!(feed.items(), [shell(ping, "ping -n 30 127.0.0.1", 2000)]);
    assert!(!feed.tracker.stop_failed(ping));

    assert_eq!(feed.feed(&msgs[3]), Some(true));
    assert_eq!(feed.items(), []);
}

/// Written by hand, in the shapes of `background.jsonl` lines 13, 20 and 58.
fn turn(method: &str, turn_id: &str, status: &str) -> Value {
    json!({
        "method": method,
        "params": {"threadId": THREAD, "turn": {"id": turn_id, "status": status}}
    })
}

/// Written by hand, in the shape of `background.jsonl` line 20.
fn command_started(turn_id: &str, item_id: &str, process_id: &str) -> Value {
    json!({
        "method": "item/started",
        "params": {"threadId": THREAD, "turnId": turn_id, "item": {
            "type": "commandExecution",
            "id": item_id,
            "command": "ping -t 127.0.0.1",
            "commandActions": [{"type": "unknown", "command": "ping -t 127.0.0.1"}],
            "processId": process_id,
            "status": "inProgress",
            "aggregatedOutput": null,
            "exitCode": null
        }}
    })
}

const THREAD: &str = "01a27254-29c1-7d41-8b90-14ec7b84da98";

#[test]
fn stopping_only_marks_this_turn() {
    let mut feed = Feed::new();
    feed.feed_all(&[
        turn("turn/started", "turn-1", "inProgress"),
        command_started("turn-1", "exec-a", "1001"),
        turn("turn/completed", "turn-1", "completed"),
        turn("turn/started", "turn-2", "inProgress"),
        command_started("turn-2", "exec-b", "1002"),
    ]);
    assert_eq!(feed.tracker.mark_stopping(THREAD, "turn-2"), ["exec-b"]);
    assert_eq!(
        feed.feed(&turn("turn/completed", "turn-2", "interrupted")),
        Some(true)
    );
    assert_eq!(feed.items(), [shell("exec-a", "ping -t 127.0.0.1", 2000)]);
    assert_eq!(feed.tracker.process_id("exec-b").as_deref(), Some("1002"));
}

#[test]
fn process_id_may_be_unknown() {
    // `approval.jsonl` line 36: a command waiting for approval has no session yet.
    let item = json!({
        "type": "commandExecution",
        "id": "exec-a1979df9-54f3-4241-955f-d84103d8e74a",
        "pluginId": null,
        "scriptPath": null,
        "command": "\"C:\\\\WINDOWS\\\\System32\\\\WindowsPowerShell\\\\v1.0\\\\powershell.exe\" -Command 'mkdir newdir'",
        "cwd": "C:\\work\\proj",
        "processId": null,
        "source": "agent",
        "status": "inProgress",
        "commandActions": [{"type": "unknown", "command": "mkdir newdir"}],
        "aggregatedOutput": null,
        "exitCode": null,
        "durationMs": null
    });
    let mut tracker = Tracker::default();
    tracker.turn_started("turn-1");
    tracker.item_started(THREAD, "turn-1", &item, 1000);
    assert_eq!(
        tracker.process_id("exec-a1979df9-54f3-4241-955f-d84103d8e74a"),
        None
    );
    assert_eq!(tracker.process_id("exec-unknown"), None);
}

#[test]
fn broken_items_are_ignored() {
    let mut tracker = Tracker::default();
    tracker.turn_started("turn-1");
    for item in [
        json!(null),
        json!({"type": "commandExecution"}),
        json!({"type": "commandExecution", "id": 7}),
        json!({"type": "agentMessage", "id": "msg-1"}),
    ] {
        assert!(!tracker.item_started(THREAD, "turn-1", &item, 1000));
        assert!(!tracker.item_completed(THREAD, &item));
    }
    assert!(!tracker.turn_completed("turn-1"));

    // No `commandActions`, a `processId` that is not a string; no command at all.
    tracker.turn_started("turn-2");
    let item =
        json!({"type": "commandExecution", "id": "exec-c", "command": "dir", "processId": 5});
    tracker.item_started(THREAD, "turn-2", &item, 1000);
    let item = json!({"type": "commandExecution", "id": "exec-d"});
    tracker.item_started(THREAD, "turn-2", &item, 2000);
    assert!(tracker.turn_completed("turn-2"));
    assert_eq!(
        tracker.items(),
        [shell("exec-c", "dir", 1000), shell("exec-d", "", 2000)]
    );
    assert_eq!(tracker.process_id("exec-c"), None);
    // The main conversation is not a child of itself.
    assert_eq!(tracker.child_turn(THREAD), None);
    assert_eq!(tracker.agent_path(THREAD), None);
}
