use super::*;

#[test]
fn a_round_forgets_only_what_it_knew() {
    let syncing = Syncing::default();
    let codes = |code| vec![code];
    assert!(syncing.keep("old", "a", &codes("link")).is_empty());
    syncing.keep("both", "a", &codes("busy"));
    syncing.keep("both", "b", &codes("link"));
    let known = syncing.problems().clone();
    // A request meanwhile, in a project that is newer than the round.
    syncing.keep("new", "a", &codes("failed"));
    syncing.forget(&known, |project, kind| (project, kind) == ("both", "a"));
    let left: Problems = [
        (
            "both".to_string(),
            [("a".to_string(), codes("busy"))].into(),
        ),
        (
            "new".to_string(),
            [("a".to_string(), codes("failed"))].into(),
        ),
    ]
    .into();
    assert_eq!(*syncing.problems(), left);
    assert!(syncing.has_failed("new", "a"));
    assert!(!syncing.has_failed("both", "a"));
    assert_eq!(syncing.keep("both", "a", &Codes::new()), ["busy"]);
    assert_eq!(syncing.problems().len(), 1);
}
