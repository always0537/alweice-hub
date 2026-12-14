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
