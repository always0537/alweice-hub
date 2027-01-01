use super::*;

#[test]
fn only_a_connected_and_compatible_machine_is_in_reach() {
    for (state, compatible, is_online) in [
        (MachineState::Connected, true, true),
        (MachineState::Connected, false, false),
        (MachineState::Connecting, true, false),
        (MachineState::Offline, true, false),
    ] {
        let view = MachineView {
            id: "m1".to_string(),
            name: "dev-box".to_string(),
            target: "me@dev-box".to_string(),
            os: "linux".to_string(),
            state,
            reason: None,
            actions: Vec::new(),
            warnings: Vec::new(),
            compatible,
            remote_version: None,
            remote_api: None,
            features: Vec::new(),
            held_build: None,
            script: None,
        };
        let machine = Machine::of(view, None);
        assert_eq!(machine.is_online, is_online, "{state:?} {compatible}");
    }
}
