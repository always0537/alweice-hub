use super::*;

/// Dotted numbers, compared number by number, as the release versions are.
fn is_newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| -> Option<Vec<u64>> { v.split('.').map(|n| n.parse().ok()).collect() };
    matches!((parse(a), parse(b)), (Some(a), Some(b)) if a > b)
}

fn view(state: MachineState, remote_version: Option<&str>) -> MachineView {
    MachineView {
        id: "m".to_string(),
        name: "m".to_string(),
        target: "wc@box".to_string(),
        os: "linux".to_string(),
        state,
        reason: None,
        actions: Vec::new(),
        warnings: Vec::new(),
        compatible: true,
        remote_version: remote_version.map(str::to_string),
        remote_api: Some(API_VERSION),
        features: Vec::new(),
        held_build: None,
    }
}

#[test]
fn this_machine_is_behind_a_newer_latest_only() {
    assert!(local_has_update("0.8.0", Some("0.9.0"), &is_newer));
    assert!(!local_has_update("0.9.0", Some("0.9.0"), &is_newer));
    assert!(!local_has_update("1.0.0", Some("0.9.0"), &is_newer));
    assert!(!local_has_update("0.8.0", None, &is_newer));
}

#[test]
fn each_machine_is_held_against_latest_and_this_machine() {
    let (local, latest) = ("0.8.0", Some("0.9.0"));
    let cases = [
        (view(MachineState::Connected, Some("0.8.0")), (true, false)),
        (view(MachineState::Connected, Some("0.9.0")), (false, true)),
        (view(MachineState::Connected, Some("1.0.0")), (false, true)),
        (view(MachineState::Offline, Some("0.8.0")), (false, false)),
        (
            view(MachineState::Connecting, Some("0.8.0")),
            (false, false),
        ),
        (view(MachineState::Connected, None), (false, false)),
    ];
    for (view, flags) in cases {
        assert_eq!(
            machine_flags(&view, local, latest, &is_newer),
            flags,
            "{view:?}"
        );
    }
}

#[test]
fn without_latest_nothing_has_an_update() {
    for remote in ["0.8.0", "0.9.0", "1.0.0"] {
        let (has_update, _) = machine_flags(
            &view(MachineState::Connected, Some(remote)),
            "0.8.0",
            None,
            &is_newer,
        );
        assert!(!has_update, "{remote}");
    }
    // Newer than this machine does not need `latest`.
    assert_eq!(
        machine_flags(
            &view(MachineState::Connected, Some("1.0.0")),
            "0.8.0",
            None,
            &is_newer
        ),
        (false, true)
    );
}

fn wanted_of(body: &str) -> Result<Wanted, ApiError> {
    wanted(Ok(Bytes::from(body.to_string())))
}

#[test]
fn local_and_machines_may_be_left_out() {
    assert_eq!(
        wanted_of("{}").unwrap(),
        Wanted {
            local: false,
            machines: vec![]
        }
    );
    assert_eq!(
        wanted_of(r#"{"local":true}"#).unwrap(),
        Wanted {
            local: true,
            machines: vec![]
        }
    );
}

#[test]
fn a_machine_given_twice_counts_once_where_first_given() {
    assert_eq!(
        wanted_of(r#"{"machines":["m2","m1","m2","m1"]}"#)
            .unwrap()
            .machines,
        ["m2", "m1"]
    );
}

#[test]
fn a_field_of_the_wrong_type_is_a_bad_request() {
    for body in [
        r#"{"local":"yes"}"#,
        r#"{"local":null}"#,
        r#"{"machines":"m1"}"#,
        r#"{"machines":[1]}"#,
        r#"{"machines":["m1",null]}"#,
        "[]",
        "not json",
    ] {
        assert_eq!(wanted_of(body).unwrap_err().code, "BAD_REQUEST", "{body}");
    }
}

#[tokio::test]
async fn a_plan_is_read_back_as_written_and_leaves_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::new(dir.path());
    assert_eq!(read_plan(dir.path(), &log), None);
    let plan = Plan {
        batch: "01JBATCH".to_string(),
        machines: vec!["m1".to_string(), "m2".to_string()],
    };
    write_plan(dir.path(), &plan).await.unwrap();
    let text = std::fs::read_to_string(dir.path().join(PLAN_FILE)).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({"batch": "01JBATCH", "machines": ["m1", "m2"]})
    );
    assert_eq!(read_plan(dir.path(), &log), Some(plan));
    let left: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(PLAN_FILE))
        .collect();
    assert_eq!(left, [PLAN_FILE]);
}

#[test]
fn a_plan_that_cannot_be_read_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::new(dir.path());
    for text in [
        "{",
        r#"{"batch":1,"machines":[]}"#,
        r#"{"machines":["m1"]}"#,
    ] {
        std::fs::write(dir.path().join(PLAN_FILE), text).unwrap();
        assert_eq!(read_plan(dir.path(), &log), None, "{text}");
        assert!(!dir.path().join(PLAN_FILE).exists(), "{text}");
    }
}

#[test]
fn a_plan_left_behind_is_a_batch_of_this_machine_and_those() {
    let updates = Updates::new(Some(Plan {
        batch: "01JBATCH".to_string(),
        machines: vec!["m1".to_string()],
    }));
    assert_eq!(
        updates.batch(),
        Some(Batch {
            id: "01JBATCH".to_string(),
            local: true,
            machines: vec!["m1".to_string()],
            started: false,
        })
    );
    assert_eq!(Updates::new(None).batch(), None);
}

#[test]
fn only_the_batch_of_the_plan_that_ended_has_started() {
    let updates = Updates::new(Some(Plan {
        batch: "01JBATCH".to_string(),
        machines: vec!["m1".to_string()],
    }));
    updates.plan_ended("01JOTHER");
    assert_eq!(updates.batch().map(|b| b.started), Some(false));
    updates.plan_ended("01JBATCH");
    assert_eq!(updates.batch().map(|b| b.started), Some(true));
    let none = Updates::new(None);
    none.plan_ended("01JBATCH");
    assert_eq!(none.batch(), None);
}
