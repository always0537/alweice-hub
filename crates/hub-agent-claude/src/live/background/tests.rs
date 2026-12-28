//! The background work rules, on messages written by hand in the shapes Claude Code 2.1.345
//! sent (the PRD-19 recordings).

use hub_agent_base::session::{BackgroundItem, BackgroundKind};
use serde_json::{Value, json};

use super::Work;

const NOW: i64 = 1_000;

fn started(id: &str, task_type: &str, backgrounded: bool) -> Value {
    json!({"type": "system", "subtype": "task_started", "task_id": id,
           "tool_use_id": format!("toolu_{id}"), "description": format!("d-{id}"),
           "is_backgrounded": backgrounded, "task_type": task_type})
}

fn changed(tasks: Value, waiting: Value) -> Value {
    json!({"type": "system", "subtype": "background_tasks_changed", "tasks": tasks,
           "waiting_task_ids": waiting})
}

fn task(id: &str, task_type: &str, start: i64) -> Value {
    json!({"task_id": id, "task_type": task_type, "description": format!("d-{id}"),
           "start_time": start})
}

fn updated(id: &str, status: &str) -> Value {
    json!({"type": "system", "subtype": "task_updated", "task_id": id,
           "patch": {"status": status}})
}

fn item(id: &str, kind: BackgroundKind, started_at: Option<i64>) -> BackgroundItem {
    BackgroundItem {
        id: id.to_string(),
        kind,
        description: format!("d-{id}"),
        started_at,
        stoppable: kind != BackgroundKind::Scheduled,
    }
}

/// The ids of the work now.
fn ids(work: &Work) -> Vec<String> {
    work.list().into_iter().map(|i| i.id).collect()
}

#[test]
fn work_rules_task_types() {
    // ① A type not listed is not taken; `local_workflow` is a sub-agent.
    let mut work = Work::default();
    work.take_system(&started("r", "remote_agent", false), NOW);
    work.take_system(&started("w", "local_workflow", false), NOW);
    work.take_system(
        &changed(json!([task("r2", "remote_agent", 5)]), json!([])),
        NOW,
    );
    assert_eq!(
        work.list(),
        [item("w", BackgroundKind::Subagent, Some(NOW))]
    );
}

#[test]
fn work_rules_snapshot_not_understood() {
    // ② Without `tasks`, or with `tasks` not a list: the list stays.
    let mut work = Work::default();
    work.take_system(
        &changed(json!([task("s", "local_bash", 5)]), json!(null)),
        NOW,
    );
    assert_eq!(
        work.changed(),
        Some(vec![item("s", BackgroundKind::Shell, Some(5))])
    );
    for message in [
        json!({"type": "system", "subtype": "background_tasks_changed"}),
        json!({"type": "system", "subtype": "background_tasks_changed", "tasks": {}}),
        json!({"type": "system", "subtype": "background_tasks_changed", "tasks": "x"}),
    ] {
        work.take_system(&message, NOW);
        assert_eq!(work.changed(), None, "{message}");
    }
    // A task without a string `task_id` is skipped, the rest is taken.
    work.take_system(
        &changed(
            json!([{"task_id": 7, "task_type": "local_bash"}, task("t", "local_bash", 6)]),
            json!([]),
        ),
        NOW,
    );
    assert_eq!(ids(&work), ["t"]);
}

#[test]
fn work_rules_waiting_and_unknown_ids() {
    // ③ A waiting id is in the list; an id never seen is not.
    let mut work = Work::default();
    work.take_system(
        &changed(json!([task("a", "local_agent", 5)]), json!([])),
        NOW,
    );
    work.take_system(&changed(json!([]), json!(["a", "nobody"])), NOW);
    assert_eq!(work.list(), [item("a", BackgroundKind::Subagent, Some(5))]);
    // `waiting_task_ids` missing or not a list is none.
    work.take_system(
        &json!({"type": "system", "subtype": "background_tasks_changed", "tasks": [],
                "waiting_task_ids": "a"}),
        NOW,
    );
    assert_eq!(ids(&work), Vec::<String>::new());
}

#[test]
fn work_rules_foreground_ends() {
    // ④ A foreground sub-agent leaves on a terminal status or a notification, not on others;
    // a `result` ends them all.
    for status in ["completed", "failed", "killed", "stopped"] {
        let mut work = Work::default();
        work.take_system(&started("f", "local_agent", false), NOW);
        assert_eq!(ids(&work), ["f"]);
        work.take_system(&updated("f", status), NOW);
        assert_eq!(ids(&work), Vec::<String>::new(), "{status}");
    }
    let mut work = Work::default();
    work.take_system(&started("f", "local_agent", false), NOW);
    for status in ["pending", "running"] {
        work.take_system(&updated("f", status), NOW);
        assert_eq!(ids(&work), ["f"], "{status}");
    }
    // `patch` not an object: no status.
    work.take_system(
        &json!({"type": "system", "subtype": "task_updated", "task_id": "f", "patch": "completed"}),
        NOW,
    );
    assert_eq!(ids(&work), ["f"]);
    work.take_system(
        &json!({"type": "system", "subtype": "task_notification", "task_id": "f",
                "status": "completed"}),
        NOW,
    );
    assert_eq!(ids(&work), Vec::<String>::new());

    let mut work = Work::default();
    work.take_system(&started("f", "local_agent", false), NOW);
    work.take_system(&started("g", "local_workflow", false), NOW);
    assert_eq!(ids(&work), ["f", "g"]);
    work.turn_ended();
    assert_eq!(ids(&work), Vec::<String>::new());

    // A foreground `local_bash` (a long foreground Bash) is not taken.
    let mut work = Work::default();
    work.take_system(&started("b", "local_bash", false), NOW);
    assert_eq!(ids(&work), Vec::<String>::new());
}

#[test]
fn work_rules_one_id_once() {
    // ⑤ In the background snapshot and the foreground set: once.
    let mut work = Work::default();
    work.take_system(&started("a", "local_agent", false), NOW);
    work.take_system(
        &changed(json!([task("a", "local_agent", 5)]), json!(["a"])),
        NOW,
    );
    assert_eq!(work.list(), [item("a", BackgroundKind::Subagent, Some(5))]);
}

#[test]
fn work_rules_order() {
    // ⑥ Tasks by start, then id; schedules by id after all tasks.
    let mut work = Work::default();
    work.take_system(
        &changed(
            json!([
                task("b", "local_bash", 5),
                task("a", "local_bash", 5),
                task("c", "local_bash", 1)
            ]),
            json!([]),
        ),
        NOW,
    );
    work.take_stop_hook(&json!({"session_crons": [
        {"id": "z", "prompt": "d-z"}, {"id": "0", "prompt": "d-0"}]}));
    assert_eq!(
        work.list(),
        [
            item("c", BackgroundKind::Shell, Some(1)),
            item("a", BackgroundKind::Shell, Some(5)),
            item("b", BackgroundKind::Shell, Some(5)),
            item("0", BackgroundKind::Scheduled, None),
            item("z", BackgroundKind::Scheduled, None),
        ]
    );
}

#[test]
fn work_rules_stop_hook() {
    // ⑦ The schedules of the Stop hook.
    let mut work = Work::default();
    work.take_stop_hook(&json!({"session_crons": [
        {"id": "k", "prompt": "d-k", "schedule": "* * * * *", "recurring": true},
        {"id": 5, "prompt": "not an id"},
        {"prompt": "no id"},
        {"id": "n"},
        {"id": "p", "prompt": 3},
    ]}));
    let bare = |id: &str| BackgroundItem {
        id: id.to_string(),
        kind: BackgroundKind::Scheduled,
        description: String::new(),
        started_at: None,
        stoppable: false,
    };
    assert_eq!(
        work.changed(),
        Some(vec![
            item("k", BackgroundKind::Scheduled, None),
            bare("n"),
            bare("p")
        ])
    );
    // Not a list: the schedules stay.
    work.take_stop_hook(&json!({"session_crons": {"id": "x"}}));
    assert_eq!(work.changed(), None);
    // Missing: none.
    work.take_stop_hook(&json!({"hook_event_name": "Stop"}));
    assert_eq!(work.changed(), Some(vec![]));
}

#[test]
fn work_rules_task_started_again() {
    // ⑧ A known id: the start stays, the kind and description are the new ones.
    let mut work = Work::default();
    work.take_system(
        &changed(json!([task("t", "local_bash", 5)]), json!([])),
        NOW,
    );
    let mut again = started("t", "local_agent", true);
    again["description"] = json!("new");
    work.take_system(&again, NOW + 1);
    assert_eq!(
        work.list(),
        [BackgroundItem {
            id: "t".to_string(),
            kind: BackgroundKind::Subagent,
            description: "new".to_string(),
            started_at: Some(5),
            stoppable: true,
        }]
    );
    // A snapshot of a known task only moves its start.
    work.take_system(
        &changed(json!([task("t", "local_bash", 9)]), json!([])),
        NOW,
    );
    assert_eq!(work.list()[0].kind, BackgroundKind::Subagent);
    assert_eq!(work.list()[0].description, "new");
    assert_eq!(work.list()[0].started_at, Some(9));
    // No string `task_id`: skipped; a description not a string is `""`.
    let mut work = Work::default();
    work.take_system(
        &json!({"type": "system", "subtype": "task_started", "task_id": 1,
                "is_backgrounded": false, "task_type": "local_agent"}),
        NOW,
    );
    work.take_system(
        &json!({"type": "system", "subtype": "task_started", "task_id": "f",
                "description": 2, "is_backgrounded": false, "task_type": "local_agent"}),
        NOW,
    );
    assert_eq!(
        work.list(),
        [BackgroundItem {
            id: "f".to_string(),
            kind: BackgroundKind::Subagent,
            description: String::new(),
            started_at: Some(NOW),
            stoppable: true,
        }]
    );
}

#[test]
fn work_rules_monitor() {
    // ⑨ A sub-agent's `Monitor` call is taken too; the snapshot's shell becomes a monitor at
    // its `task_started`.
    let mut work = Work::default();
    work.take_assistant(
        &json!({"type": "assistant", "parent_tool_use_id": "toolu_parent",
        "message": {"content": [
            {"type": "tool_use", "id": "toolu_m", "name": "Monitor", "input": {}},
            {"type": "tool_use", "id": "toolu_s", "name": "Bash", "input": {}}]}}),
    );
    work.take_system(
        &changed(
            json!([task("m", "local_bash", 5), task("s", "local_bash", 6)]),
            json!([]),
        ),
        NOW,
    );
    assert_eq!(
        work.changed(),
        Some(vec![
            item("m", BackgroundKind::Shell, Some(5)),
            item("s", BackgroundKind::Shell, Some(6)),
        ])
    );
    work.take_system(&started("m", "local_bash", true), NOW);
    work.take_system(&started("s", "local_bash", true), NOW);
    assert_eq!(
        work.changed(),
        Some(vec![
            item("m", BackgroundKind::Monitor, Some(5)),
            item("s", BackgroundKind::Shell, Some(6)),
        ])
    );
    // The call is matched once: it is not waited for any more.
    assert!(work.monitor_calls.is_empty());
}

#[test]
fn work_rules_stoppable() {
    // ⑩ Every task is stoppable (a background shell, a background sub-agent, a workflow, a
    // monitor, a foreground sub-agent); a schedule is not. Looked at before the turn's
    // `result`, while the foreground sub-agent runs.
    let mut work = Work::default();
    work.take_assistant(&json!({"type": "assistant", "message": {"content": [
        {"type": "tool_use", "id": "toolu_m", "name": "Monitor", "input": {}}]}}));
    work.take_system(
        &changed(
            json!([
                task("s", "local_bash", 1),
                task("a", "local_agent", 2),
                task("w", "local_workflow", 3),
                task("m", "local_bash", 4)
            ]),
            json!([]),
        ),
        NOW,
    );
    work.take_system(&started("m", "local_bash", true), NOW);
    work.take_system(&started("f", "local_agent", false), NOW);
    work.take_stop_hook(&json!({"session_crons": [{"id": "c", "prompt": "d-c"}]}));
    let list = work.list();
    let kinds: Vec<_> = list
        .iter()
        .map(|i| (i.id.as_str(), i.kind, i.stoppable))
        .collect();
    assert_eq!(
        kinds,
        [
            ("s", BackgroundKind::Shell, true),
            ("a", BackgroundKind::Subagent, true),
            ("w", BackgroundKind::Subagent, true),
            ("m", BackgroundKind::Monitor, true),
            ("f", BackgroundKind::Subagent, true),
            ("c", BackgroundKind::Scheduled, false),
        ]
    );
}
