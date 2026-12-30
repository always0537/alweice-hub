use super::*;

#[test]
fn the_lists_used_last_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let tools = ServiceTools::new(Log::new(dir.path()));
    let has = |n: usize| tools.list(&n.to_string()).is_some();
    for n in 0..KEPT {
        tools.keep(n.to_string(), Vec::new());
    }
    // One was used, one given again: both are newer than the others now.
    assert!(has(0));
    tools.keep("1".to_string(), Vec::new());
    tools.keep("new".to_string(), Vec::new());
    assert!(!has(2));
    for n in (0..KEPT).filter(|n| *n != 2) {
        assert!(has(n), "{n}");
    }
    assert!(tools.list("new").is_some());
}
