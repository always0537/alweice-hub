//! Codex's background work, from notifications recorded from Codex 0.149.1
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

/// Written by hand, in the shapes of `turn/started` and `turn/completed` Codex sends.
fn turn(method: &str, turn_id: &str, status: &str) -> Value {
    json!({
        "method": method,
        "params": {"threadId": THREAD, "turn": {"id": turn_id, "status": status}}
    })
}

/// Written by hand, in the shape of a command's `item/started` Codex sends.
fn command_started(turn_id: &str, item_id: &str, process_id: &str) -> Value {
    command_in(THREAD, turn_id, item_id, process_id)
}

/// Written by hand, in the shape of a command's `item/started` Codex sends.
fn command_in(thread_id: &str, turn_id: &str, item_id: &str, process_id: &str) -> Value {
    json!({
        "method": "item/started",
        "params": {"threadId": thread_id, "turnId": turn_id, "item": {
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
    // Recorded from Codex 0.149.1: a command waiting for approval has no session yet.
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

fn subagent(id: &str, path: &str, started_at: i64) -> BackgroundItem {
    BackgroundItem {
        id: id.to_string(),
        kind: BackgroundKind::Subagent,
        description: path.to_string(),
        started_at: Some(started_at),
        stoppable: true,
    }
}

const PING_CHECK: &str = "01a272b9-3567-7040-8956-fbc3ce931c28";

#[test]
fn subagent_running_after_the_turn_is_background() {
    let msgs = fixture("background_subagent.jsonl");
    let child_turn = msgs[3]["params"]["turn"]["id"].as_str().unwrap();
    let mut feed = Feed::new();
    // The child's turn starts while the main one still runs.
    assert_eq!(
        feed.feed_all(&msgs[0..4]),
        [None, Some(false), Some(false), Some(false)]
    );
    assert_eq!(feed.items(), []);

    assert_eq!(feed.feed(&msgs[4]), Some(true));
    let listed = [subagent(PING_CHECK, "/root/ping_check", 4000)];
    assert_eq!(feed.items(), listed);
    assert_eq!(
        feed.tracker.child_turn(PING_CHECK).as_deref(),
        Some(child_turn)
    );

    // The child's own `ping -n 20`.
    assert_eq!(feed.feed_all(&msgs[5..7]), [Some(false), Some(false)]);
    assert_eq!(feed.items(), listed);

    assert_eq!(feed.feed(&msgs[7]), Some(true));
    assert_eq!(feed.items(), []);
    assert_eq!(feed.tracker.child_turn(PING_CHECK), None);

    // The main conversation's next turn waits on it with `collabAgentToolCall`.
    assert_eq!(
        feed.feed_all(&msgs[8..12]),
        [None, Some(false), Some(false), Some(false)]
    );
    assert_eq!(feed.items(), []);
}

/// Written by hand, in the shape of a `turn/*` notification Codex sends.
fn thread_turn(method: &str, thread_id: &str, turn_id: &str) -> Value {
    json!({
        "method": method,
        "params": {"threadId": thread_id, "turn": {"id": turn_id, "status": "inProgress"}}
    })
}

/// Written by hand, in the shape of the `subAgentActivity` item Codex sends.
fn subagent_started(thread_id: &str, turn_id: &str, child: &str, path: &str) -> Value {
    json!({
        "method": "item/started",
        "params": {"threadId": thread_id, "turnId": turn_id, "item": {
            "type": "subAgentActivity",
            "id": "call_1",
            "kind": "started",
            "agentThreadId": child,
            "agentPath": path
        }}
    })
}

#[test]
fn subagent_comes_back_on_a_new_turn() {
    let msgs = fixture("background_subagent.jsonl");
    let mut feed = Feed::new();
    feed.feed_all(&msgs[0..8]);
    assert_eq!(feed.items(), []);

    let again = feed.next_ms();
    assert_eq!(
        feed.feed(&thread_turn("turn/started", PING_CHECK, "child-turn-2")),
        Some(true)
    );
    assert_eq!(
        feed.items(),
        [subagent(PING_CHECK, "/root/ping_check", again)]
    );
    assert_eq!(
        feed.tracker.child_turn(PING_CHECK).as_deref(),
        Some("child-turn-2")
    );
}

#[test]
fn stopping_a_subagent_marks_its_commands() {
    let msgs = fixture("background_stop_subagent.jsonl");
    let child = msgs[3]["params"]["threadId"].as_str().unwrap();
    let child_turn = msgs[3]["params"]["turn"]["id"].as_str().unwrap();
    let ping = "exec-172c3137-54af-4ad1-8731-d339f605818b";
    let mut feed = Feed::new();
    feed.feed_all(&msgs[0..6]);
    assert_eq!(feed.items(), [subagent(child, "/root/run_ping", 4000)]);

    assert_eq!(feed.tracker.child_turn(child).as_deref(), Some(child_turn));
    assert_eq!(feed.tracker.mark_stopping(child, child_turn), [ping]);
    assert_eq!(feed.tracker.process_id(ping).as_deref(), Some("73821"));

    // `interrupted`.
    assert_eq!(feed.feed(&msgs[6]), Some(true));
    assert_eq!(feed.items(), []);
    // Terminated: `failed`.
    assert_eq!(feed.feed(&msgs[7]), Some(false));
    assert_eq!(feed.items(), []);
}

const MAIN: &str = "01a272b9-24f5-7eb1-923c-ab9436610853";
const STRANGER: &str = "01a272b9-0000-7000-8000-000000000000";

#[test]
fn unknown_threads_are_ignored() {
    // Written by hand: a command left running, then a thread nobody started.
    let mut feed = Feed::new();
    feed.feed_all(&[
        thread_turn("turn/started", THREAD, "turn-1"),
        command_started("turn-1", "exec-a", "1001"),
        thread_turn("turn/completed", THREAD, "turn-1"),
    ]);
    let listed = feed.items();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        feed.feed(&thread_turn("turn/started", STRANGER, "turn-x")),
        Some(false)
    );
    assert_eq!(
        feed.feed(&thread_turn("turn/completed", STRANGER, "turn-x")),
        Some(false)
    );
    assert_eq!(feed.items(), listed);
    assert_eq!(feed.tracker.child_turn(STRANGER), None);
}

#[test]
fn agent_path_of_children() {
    let msgs = fixture("background_subagent.jsonl");
    let mut feed = Feed::new();
    feed.feed_all(&msgs[0..5]);
    assert_eq!(
        feed.tracker.agent_path(PING_CHECK).as_deref(),
        Some("/root/ping_check")
    );
    assert_eq!(feed.tracker.agent_path(STRANGER), None);
    assert_eq!(feed.tracker.agent_path(MAIN), None);

    // Written by hand: a subagent the child starts is not followed.
    let grandchild = "01a272b9-1111-7000-8000-000000000000";
    feed.feed(&subagent_started(
        PING_CHECK,
        "turn-c",
        grandchild,
        "/root/ping_check/deeper",
    ));
    assert_eq!(feed.tracker.agent_path(grandchild), None);
    assert!(
        !feed
            .tracker
            .child_turn_started(grandchild, "turn-g", 99_000)
    );
}

#[test]
fn nothing_is_background_while_a_turn_runs() {
    // Written by hand.
    let mut feed = Feed::new();
    feed.feed_all(&[
        thread_turn("turn/started", MAIN, "turn-1"),
        subagent_started(MAIN, "turn-1", PING_CHECK, "/root/ping_check"),
    ]);
    let child_started = feed.next_ms();
    assert_eq!(
        feed.feed(&thread_turn("turn/started", PING_CHECK, "child-turn-1")),
        Some(false)
    );
    assert_eq!(feed.items(), []);
    assert_eq!(
        feed.feed(&thread_turn("turn/completed", MAIN, "turn-1")),
        Some(true)
    );
    assert_eq!(
        feed.items(),
        [subagent(PING_CHECK, "/root/ping_check", child_started)]
    );
}

#[test]
fn subagent_command_left_running_is_background() {
    let msgs = fixture("background_stop_subagent.jsonl");
    let child = msgs[3]["params"]["threadId"].as_str().unwrap();
    let ping = "exec-172c3137-54af-4ad1-8731-d339f605818b";
    let mut feed = Feed::new();
    feed.feed_all(&msgs[0..6]);
    assert_eq!(feed.items(), [subagent(child, "/root/run_ping", 4000)]);
    assert_eq!(feed.tracker.thread_of(ping).as_deref(), Some(child));

    // The child's turn ends with its `ping -n 30` still running, which was not marked stopping.
    assert_eq!(feed.feed(&msgs[6]), Some(true));
    assert_eq!(feed.items(), [shell(ping, "ping -n 30 127.0.0.1", 6000)]);
    assert_eq!(feed.tracker.thread_of(ping).as_deref(), Some(child));

    assert_eq!(feed.feed(&msgs[7]), Some(true));
    assert_eq!(feed.items(), []);
    assert_eq!(feed.tracker.thread_of(ping), None);
}

#[test]
fn grandchildren_are_ignored() {
    // Written by hand: the child starts a subagent of its own, which starts another.
    let grandchild = "01a272b9-1111-7000-8000-000000000000";
    let great = "01a272b9-2222-7000-8000-000000000000";
    let mut feed = Feed::new();
    feed.feed_all(&[
        thread_turn("turn/started", MAIN, "turn-1"),
        subagent_started(MAIN, "turn-1", PING_CHECK, "/root/ping_check"),
        thread_turn("turn/started", PING_CHECK, "child-turn-1"),
        subagent_started(
            PING_CHECK,
            "child-turn-1",
            grandchild,
            "/root/ping_check/deeper",
        ),
        thread_turn("turn/completed", MAIN, "turn-1"),
    ]);
    let listed = [subagent(PING_CHECK, "/root/ping_check", 3000)];
    assert_eq!(feed.items(), listed);

    assert_eq!(
        feed.feed(&subagent_started(
            grandchild,
            "turn-g",
            great,
            "/root/ping_check/deeper/more"
        )),
        Some(false)
    );
    for (thread_id, item_id) in [(grandchild, "exec-g"), (great, "exec-gg")] {
        assert_eq!(
            feed.feed(&command_in(thread_id, "turn-g", item_id, "2001")),
            Some(false)
        );
        assert_eq!(feed.tracker.thread_of(item_id), None);
        assert_eq!(feed.tracker.process_id(item_id), None);
        assert_eq!(feed.tracker.agent_path(thread_id), None);
        assert_eq!(
            feed.feed(&thread_turn("turn/started", thread_id, "turn-g")),
            Some(false)
        );
    }
    assert_eq!(feed.items(), listed);

    assert_eq!(
        feed.feed(&thread_turn("turn/completed", PING_CHECK, "child-turn-1")),
        Some(true)
    );
    assert_eq!(feed.items(), []);
    let completed = json!({"type": "commandExecution", "id": "exec-g", "status": "completed"});
    assert!(!feed.tracker.item_completed(grandchild, &completed));
    assert_eq!(
        feed.tracker.mark_stopping(grandchild, "turn-g"),
        Vec::<String>::new()
    );
}
