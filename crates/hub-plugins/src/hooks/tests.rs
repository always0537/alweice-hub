use super::Hooks;

#[test]
fn updates_are_on() {
    assert!(Hooks::default().auto_updates());
}
