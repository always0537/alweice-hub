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
