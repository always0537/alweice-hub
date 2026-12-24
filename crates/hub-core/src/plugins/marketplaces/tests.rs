use super::super::folder::tests::write;
use super::*;

#[test]
fn a_swap_that_fails_changes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let at = |name: &str| tmp.path().join(name);
    let text = |name: &str| fs::read_to_string(at(name).join("x")).ok();
    write(&at("current"), "x", "old");

    // There is nothing new to put there.
    let done = swap(&at("new"), &at("current"), &at("old"), || Ok(()));
    assert!(
        done.unwrap_err()
            .starts_with("cannot replace a marketplace: ")
    );
    assert_eq!(text("current").as_deref(), Some("old"));

    write(&at("new"), "x", "new");
    let refused = || Err("no".to_string());
    let done = swap(&at("new"), &at("current"), &at("old"), refused);
    assert_eq!(done, Err("no".to_string()));
    assert_eq!(text("current").as_deref(), Some("old"));

    let done = swap(&at("new"), &at("current"), &at("old"), || Ok(()));
    assert_eq!(done, Ok(()));
    assert_eq!(text("current").as_deref(), Some("new"));
    assert_eq!(text("old").as_deref(), Some("old"));
}
