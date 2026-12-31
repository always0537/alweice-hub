use serde_json::json;

use super::*;
use crate::testing::{ONE, TWO};

fn signed_in(one: Option<u64>, two: Option<u64>) -> impl Fn(&str) -> Option<u64> {
    move |service| if service == ONE.id() { one } else { two }
}

fn memos(board: &Board) -> Vec<Memo> {
    let signed_in = board.columns.iter().filter_map(|c| c.signed_in.as_ref());
    signed_in.map(|s| s.memo.clone()).collect()
}

fn follow(board: &mut Board, one: Option<u64>, two: Option<u64>) -> Vec<&'static str> {
    let updates = board.follow_sign_ins(signed_in(one, two), 1000);
    updates
        .iter()
        .map(|update| update.visit.host.id())
        .collect()
}

#[test]
fn what_a_host_remembers() {
    let mut board = Board::new(vec![&ONE, &TWO], signed_in(Some(1), Some(1)));
    let [one, two] = &memos(&board)[..] else {
        panic!("two hosts are signed in");
    };
    one.set("me", json!("Ann"));
    assert_eq!(two.get("me"), None);
    two.set("me", json!("Bo"));

    assert!(follow(&mut board, Some(1), Some(1)).is_empty());
    let me = |board: &Board| -> Vec<_> { memos(board).iter().map(|m| m.get("me")).collect() };
    assert_eq!(me(&board), [Some(json!("Ann")), Some(json!("Bo"))]);

    assert_eq!(follow(&mut board, Some(2), Some(1)), ["one"]);
    assert_eq!(me(&board), [None, Some(json!("Bo"))]);

    assert!(follow(&mut board, Some(2), None).is_empty());
    assert_eq!(me(&board), [None]);
    assert_eq!(follow(&mut board, Some(2), Some(3)), ["two"]);
    assert_eq!(me(&board), [None, None]);
}

#[test]
fn a_clock_set_back_does_not_stop_the_updates() {
    let mut board = Board::new(vec![&ONE], signed_in(Some(1), None));
    let update = board.start_older_than(45, 1000).remove(0);
    board.finish(&update, Some(1), Ok(Vec::new()), 1000);
    assert!(board.start_older_than(45, 1044).is_empty());
    assert_eq!(board.start_older_than(45, 500).len(), 1);
}

#[test]
fn what_was_read_with_another_sign_in_is_dropped() {
    let too_late = || Err(HostError::Refused("Too late".to_string()));
    let mut board = Board::new(vec![&ONE], signed_in(Some(1), None));
    let unread = board.view();
    let update = board.start_older_than(0, 1000).remove(0);
    board.finish(&update, None, too_late(), 1000);
    assert_eq!(board.view(), unread);

    let old = board.start_older_than(0, 1000).remove(0);
    let new = board
        .follow_sign_ins(signed_in(Some(2), None), 1000)
        .remove(0);
    let updating = board.view();
    assert!(updating.updating);
    board.finish(&old, Some(2), too_late(), 1000);
    assert_eq!(board.view(), updating);
    board.finish(&new, Some(2), Ok(Vec::new()), 1000);
    assert!(!board.view().updating);
}

fn keys(board: &Board) -> Vec<String> {
    let view = board.view();
    view.pulls.into_iter().map(|pull| pull.key).collect()
}

#[test]
fn an_older_list_undoes_nothing() {
    let (merged, approved, other) = (ONE.pull(1, 10), ONE.pull(2, 20), ONE.pull(3, 30));
    let listed = || Ok(vec![merged.clone(), approved.clone(), other.clone()]);
    let mut board = Board::new(vec![&ONE], signed_in(Some(1), None));
    let update = board.start_older_than(0, 1000).remove(0);
    board.finish(&update, Some(1), listed(), 1000);

    let older = board.start_older_than(0, 1000).remove(0);
    board.put(&older.visit, &merged.key(), None);
    let newer = ONE.pull(2, 25);
    board.put(&older.visit, &approved.key(), Some(newer.clone()));
    board.finish(&older, Some(1), listed(), 1000);
    assert_eq!(keys(&board), [other.key(), newer.key()]);
    let (_, kept) = board.find(&newer.key(), 1000).unwrap();
    assert_eq!(kept, newer);

    let later = board.start_older_than(0, 1000).remove(0);
    board.finish(&later, Some(1), listed(), 1000);
    assert_eq!(keys(&board).len(), 3);
}

#[test]
fn a_look_from_before_another_change_is_dropped() {
    let pull = ONE.pull(1, 10);
    let key = pull.key();
    let mut board = Board::new(vec![&ONE], signed_in(Some(1), None));
    let visit = board.start_older_than(0, 1000).remove(0).visit;
    let first = board.put(&visit, &key, Some(pull.clone())).unwrap();
    let second = board.put(&visit, &key, None).unwrap();
    board.put_unless_changed(&visit, &key, first, Some(pull.clone()));
    assert!(keys(&board).is_empty());
    board.put_unless_changed(&visit, &key, second, Some(pull));
    assert_eq!(keys(&board), std::slice::from_ref(&key));

    follow(&mut board, Some(2), None);
    assert_eq!(board.put(&visit, &key, None), None);
}
