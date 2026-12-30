use hub_agent_base::session::{BackgroundItem, BackgroundKind};
use serde_json::{Value, json};

use super::OpenCalls;

fn call(id: &str, name: &str, status: &str, raw: Value) -> Value {
    json!({
        "sessionUpdate": "tool_call",
        "toolCallId": id,
        "name": name,
        "status": status,
        "rawInput": raw,
    })
}

fn item(id: &str, kind: BackgroundKind, description: &str, at: i64) -> BackgroundItem {
    BackgroundItem {
        id: id.to_string(),
        kind,
        description: description.to_string(),
        started_at: Some(at),
        stoppable: false,
    }
}

fn list_after(updates: &[(Value, i64)]) -> Vec<BackgroundItem> {
    let mut open = OpenCalls::default();
    for (update, at) in updates {
        open.take(update, *at);
    }
    open.changed().unwrap_or_default()
}

fn daemon(id: &str, command: &str) -> Value {
    call(
        id,
        "run_command",
        "in_progress",
        json!({"CommandLine": command, "IsDaemon": true}),
    )
}

fn schedule(id: &str, prompt: &str) -> Value {
    call(
        id,
        "schedule",
        "in_progress",
        json!({"CronExpression": "* * * * *", "Prompt": prompt}),
    )
}

#[test]
fn open_call_rules() {
    assert_eq!(
        list_after(&[(daemon("c1", "sleep 30"), 5)]),
        vec![item("c1", BackgroundKind::Shell, "sleep 30", 5)]
    );
    let mut pending = daemon("c1", "sleep 30");
    pending["status"] = json!("pending");
    pending["sessionUpdate"] = json!("tool_call_update");
    assert_eq!(
        list_after(&[(pending, 5)]),
        vec![item("c1", BackgroundKind::Shell, "sleep 30", 5)]
    );
    for raw in [
        json!({"CommandLine": "x", "IsDaemon": false}),
        json!({"CommandLine": "x"}),
        json!({"CommandLine": "x", "IsDaemon": "true"}),
    ] {
        assert_eq!(
            list_after(&[(call("c1", "run_command", "in_progress", raw), 5)]),
            vec![]
        );
    }
    assert_eq!(
        list_after(&[(
            call(
                "c1",
                "run_command",
                "in_progress",
                json!({"CommandLine": 7, "IsDaemon": true})
            ),
            5
        )]),
        vec![item("c1", BackgroundKind::Shell, "", 5)]
    );

    assert_eq!(
        list_after(&[(schedule("s1", "tick"), 5)]),
        vec![item("s1", BackgroundKind::Scheduled, "tick", 5)]
    );
    assert_eq!(
        list_after(&[(
            call(
                "s1",
                "schedule",
                "in_progress",
                json!({"DurationSeconds": 60})
            ),
            5
        )]),
        vec![item("s1", BackgroundKind::Scheduled, "", 5)]
    );

    for name in ["invoke_subagent", "manage_task", "view_file"] {
        assert_eq!(
            list_after(&[(
                call(
                    "t1",
                    name,
                    "in_progress",
                    json!({"IsDaemon": true, "Prompt": "p"})
                ),
                5
            )]),
            vec![]
        );
    }

    let mut no_name = schedule("s1", "tick");
    no_name.as_object_mut().unwrap().remove("name");
    let mut no_input = schedule("s1", "tick");
    no_input.as_object_mut().unwrap().remove("rawInput");
    let mut odd_input = schedule("s1", "tick");
    odd_input["rawInput"] = json!("tick");
    for update in [no_name, no_input, odd_input] {
        assert_eq!(list_after(&[(update, 5)]), vec![]);
    }

    for status in ["completed", "failed"] {
        let done =
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "s1", "status": status});
        assert_eq!(
            list_after(&[(schedule("s1", "tick"), 5), (done, 6)]),
            vec![]
        );
        let other =
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "zz", "status": status});
        assert_eq!(
            list_after(&[(schedule("s1", "tick"), 5), (other, 6)]),
            vec![item("s1", BackgroundKind::Scheduled, "tick", 5)]
        );
    }

    let no_status = json!({"sessionUpdate": "tool_call_update", "toolCallId": "s1"});
    let mut odd_status = schedule("s1", "tick");
    odd_status["status"] = json!("waiting");
    for update in [no_status, odd_status] {
        assert_eq!(
            list_after(&[(schedule("s1", "tick"), 5), (update, 6)]),
            vec![item("s1", BackgroundKind::Scheduled, "tick", 5)]
        );
    }
    let mut odd_first = schedule("s2", "tick");
    odd_first["status"] = json!("waiting");
    assert_eq!(list_after(&[(odd_first, 5)]), vec![]);

    assert_eq!(
        list_after(&[(schedule("s1", "tick"), 5), (schedule("s1", "tock"), 9)]),
        vec![item("s1", BackgroundKind::Scheduled, "tock", 5)]
    );

    assert_eq!(
        list_after(&[(
            schedule("5d0f3c2a-8b1e-4f6a-9c7d-2e4b6a8c0f13:call_1", "tick"),
            5
        )]),
        vec![]
    );
    assert_eq!(
        list_after(&[(schedule("call_1:x", "tick"), 5)]),
        vec![item("call_1:x", BackgroundKind::Scheduled, "tick", 5)]
    );

    let mut chunk = schedule("s1", "tick");
    chunk["sessionUpdate"] = json!("agent_message_chunk");
    assert_eq!(list_after(&[(chunk, 5)]), vec![]);
}

#[test]
fn open_calls_are_ordered_by_start_then_id() {
    assert_eq!(
        list_after(&[
            (schedule("b", "1"), 7),
            (daemon("c", "2"), 3),
            (schedule("a", "3"), 7),
        ]),
        vec![
            item("c", BackgroundKind::Shell, "2", 3),
            item("a", BackgroundKind::Scheduled, "3", 7),
            item("b", BackgroundKind::Scheduled, "1", 7),
        ]
    );
}

#[test]
fn open_calls_change_only_when_the_list_does() {
    let mut open = OpenCalls::default();
    assert_eq!(open.changed(), None);

    open.take(&schedule("s1", "tick"), 5);
    let first = vec![item("s1", BackgroundKind::Scheduled, "tick", 5)];
    assert_eq!(open.changed(), Some(first));
    open.take(&schedule("s1", "tick"), 9);
    assert_eq!(open.changed(), None);
    open.take(
        &call(
            "t1",
            "manage_task",
            "in_progress",
            json!({"Action": "list"}),
        ),
        10,
    );
    assert_eq!(open.changed(), None);
    open.take(&schedule("s1", "tock"), 11);
    assert_eq!(
        open.changed(),
        Some(vec![item("s1", BackgroundKind::Scheduled, "tock", 5)])
    );

    open.take(
        &json!({"sessionUpdate": "tool_call_update", "toolCallId": "s1", "status": "completed"}),
        12,
    );
    assert_eq!(open.changed(), Some(vec![]));
    assert_eq!(open.changed(), None);
}
