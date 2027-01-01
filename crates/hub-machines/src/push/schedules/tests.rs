use super::*;
use crate::push::crypto::MAX_PAYLOAD;

const ID: &str = "01JZZZZZZZZZZZZZZZZZZZZZZZ";

fn pushed(schedule: &str, name: &str) -> (Value, String) {
    push_of(&json!({ "schedule": schedule, "name": name, "waitsFor": null }))
}

fn push_of(data: &Value) -> (Value, String) {
    let (body, topic) = ScheduleNotice::read(data).unwrap().push();
    assert!(body.len() <= MAX_PAYLOAD, "{} bytes", body.len());
    (serde_json::from_slice(&body).unwrap(), topic)
}

#[test]
fn says_which_schedule() {
    let (body, topic) = pushed(ID, "Daily work");
    assert_eq!(
        body,
        json!({ "v": 1, "kind": "schedule", "schedule": ID, "name": "Daily work" })
    );
    assert_eq!(topic, payload::topic(&format!("schedule-{ID}")));
    assert_eq!(pushed(ID, "Renamed").1, topic);
    assert_ne!(pushed("01K", "Daily work").1, topic);
}

#[test]
fn says_which_machine_it_waits_for() {
    let waiting = |machine: &str| {
        push_of(&json!({ "schedule": ID, "name": "Daily work", "waitsFor": machine }))
    };
    let (body, topic) = waiting("wc-41");
    assert_eq!(
        body,
        json!({ "v": 1, "kind": "schedule", "schedule": ID, "name": "Daily work",
                "waitsFor": "wc-41" })
    );
    assert_eq!(topic, pushed(ID, "Daily work").1);
    assert_eq!(waiting(&"é".repeat(300)).0["waitsFor"], "é".repeat(64));
}

#[test]
fn a_long_name_is_cut_and_fits() {
    for letter in ["é", "😀", "\u{1}"] {
        let (body, _) = pushed(ID, &letter.repeat(300));
        assert_eq!(body["name"], json!(letter.repeat(64)));
    }
}

#[test]
fn what_makes_no_sense_is_dropped() {
    for data in [
        Value::Null,
        json!("01J"),
        json!({ "name": "Daily work" }),
        json!({ "schedule": 7, "name": "Daily work" }),
        json!({ "schedule": ID }),
        json!({ "schedule": ID, "name": 7 }),
    ] {
        assert_eq!(ScheduleNotice::read(&data), None, "{data}");
    }
}
