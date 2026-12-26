use serde_json::{Value, json};

use super::*;
use crate::machines::MachineState;

fn machine(id: &str, name: &str) -> MachineView {
    MachineView {
        id: id.to_string(),
        name: name.to_string(),
        target: "me@dev-box".to_string(),
        os: "linux".to_string(),
        state: MachineState::Connected,
        reason: None,
        actions: Vec::new(),
        warnings: Vec::new(),
        compatible: true,
        remote_version: None,
        remote_api: None,
        features: Vec::new(),
        held_build: None,
    }
}

fn notice(machine: &str) -> RemoteNotice {
    RemoteNotice {
        machine: machine.to_string(),
        session: "S".to_string(),
        kind: NoticeKind::Done,
        title: "Fix login bug".to_string(),
    }
}

fn body(pushed: &(Vec<u8>, String)) -> Value {
    serde_json::from_slice(&pushed.0).unwrap()
}

#[test]
fn a_remote_notice_takes_the_machines_name_on_the_list() {
    let list = [machine("m0", "other"), machine("m1", "dev-box")];
    let pushed = remote_push(&notice("m1"), &list).unwrap();
    assert_eq!(
        body(&pushed),
        json!({"v": 1, "kind": "done", "session": "S", "title": "Fix login bug",
               "machine": {"id": "m1", "name": "dev-box"}})
    );
    assert_eq!(pushed.1, payload::remote_topic("m1", "S"));
    // Renamed: the name it has now.
    let pushed = remote_push(&notice("m1"), &[machine("m1", "gpu")]).unwrap();
    assert_eq!(body(&pushed)["machine"]["name"], "gpu");
}

#[test]
fn a_removed_machines_notice_is_not_sent() {
    assert_eq!(remote_push(&notice("m1"), &[machine("m0", "other")]), None);
    assert_eq!(remote_push(&notice("m1"), &[]), None);
}

fn ended(to: &str, state: EndState, failed: u64) -> TransferNotice {
    TransferNotice::Ended {
        id: "T1".to_string(),
        name: "photos".to_string(),
        to: to.to_string(),
        state,
        failed,
    }
}

fn stuck(to: &str, wait: Value) -> TransferNotice {
    TransferNotice::Stuck {
        id: "T1".to_string(),
        name: "photos".to_string(),
        to: to.to_string(),
        wait,
    }
}

#[test]
fn a_transfer_that_ended_names_where_it_went() {
    let list = [machine("m0", "other"), machine("m1", "linux-41")];
    let pushed = transfer_push(&ended("m1", EndState::Done, 0), &list).unwrap();
    assert_eq!(
        body(&pushed),
        json!({"v": 1, "kind": "transfer", "event": "done", "id": "T1", "name": "photos",
               "to": "linux-41"})
    );
    assert_eq!(pushed.1, payload::topic("transfer-T1"));
    let pushed = transfer_push(&ended("m1", EndState::Partial, 3), &list).unwrap();
    assert_eq!(
        body(&pushed),
        json!({"v": 1, "kind": "transfer", "event": "partial", "id": "T1", "name": "photos",
               "to": "linux-41", "failed": 3})
    );
    let pushed = transfer_push(&ended("m1", EndState::Failed, 2), &list).unwrap();
    assert_eq!(
        body(&pushed),
        json!({"v": 1, "kind": "transfer", "event": "failed", "id": "T1", "name": "photos",
               "to": "linux-41"})
    );
    let pushed = transfer_push(&ended("local", EndState::Done, 0), &list).unwrap();
    assert_eq!(body(&pushed)["to"], Value::Null);
}

#[test]
fn a_transfer_cancelled_or_to_a_removed_machine_is_not_pushed() {
    let list = [machine("m1", "linux-41")];
    assert_eq!(
        transfer_push(&ended("m1", EndState::Cancelled, 0), &list),
        None
    );
    assert_eq!(transfer_push(&ended("m2", EndState::Done, 0), &list), None);
    let wait = json!({"machine": "m2", "why": "offline", "need": null});
    assert_eq!(transfer_push(&stuck("m1", wait), &list), None);
}

#[test]
fn a_stuck_transfer_says_why_it_waits() {
    let list = [machine("m1", "linux-41")];
    let wait = json!({"machine": "m1", "why": "offline", "need": null});
    let pushed = transfer_push(&stuck("m1", wait), &list).unwrap();
    assert_eq!(
        body(&pushed),
        json!({"v": 1, "kind": "transfer", "event": "stuck", "id": "T1", "name": "photos",
               "to": "linux-41",
               "wait": {"machine": "linux-41", "why": "offline", "need": null}})
    );
    assert_eq!(pushed.1, payload::topic("transfer-T1"));
    let wait = json!({"machine": "local", "why": "incompatible", "need": "0.11.0"});
    let pushed = transfer_push(&stuck("m1", wait), &list).unwrap();
    assert_eq!(
        body(&pushed)["wait"],
        json!({"machine": null, "why": "incompatible", "need": "0.11.0"})
    );
}

#[test]
fn a_wait_that_does_not_say_where_and_why_is_not_pushed() {
    let list = [machine("m1", "linux-41")];
    for wait in [
        Value::Null,
        json!("offline"),
        json!({"why": "offline"}),
        json!({"machine": "m1"}),
        json!({"machine": 1, "why": "offline"}),
    ] {
        assert_eq!(
            transfer_push(&stuck("m1", wait.clone()), &list),
            None,
            "{wait}"
        );
    }
}
