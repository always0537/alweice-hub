use super::*;

fn paths(n: usize) -> Vec<PathBuf> {
    (0..n).map(|i| PathBuf::from(format!("/f{i}"))).collect()
}

fn me() -> Owner {
    Owner::Cookie("me".into())
}

#[test]
fn a_code_is_used_once_by_its_owner() {
    let b = Batches::default();
    let code = b.add(None, me(), paths(2), 100).unwrap();
    assert_eq!(code.len(), 32);
    assert_eq!(b.take(&code, &me(), 100).unwrap(), paths(2));
    assert_eq!(b.take(&code, &me(), 100).unwrap_err().code, "BATCH_GONE");
}

#[test]
fn another_owner_neither_uses_nor_spoils_a_code() {
    let b = Batches::default();
    let code = b.add(None, me(), paths(1), 100).unwrap();
    let other = Owner::Cookie("other".into());
    assert_eq!(b.take(&code, &other, 100).unwrap_err().code, "BATCH_GONE");
    assert_eq!(
        b.take(&code, &Owner::Forwarded, 100).unwrap_err().code,
        "BATCH_GONE"
    );
    let e = b.add(Some(&code), other, paths(1), 100).unwrap_err();
    assert_eq!(e.code, "BATCH_GONE");
    assert_eq!(b.take(&code, &me(), 100).unwrap(), paths(1));
}

#[test]
fn a_code_lives_a_minute_from_its_last_addition() {
    let b = Batches::default();
    let code = b.add(None, me(), paths(1), 100).unwrap();
    assert_eq!(b.add(Some(&code), me(), paths(1), 150).unwrap(), code);
    assert_eq!(b.take(&code, &me(), 210).unwrap().len(), 2);
    let code = b.add(None, me(), paths(1), 300).unwrap();
    assert_eq!(b.take(&code, &me(), 361).unwrap_err().code, "BATCH_GONE");
}

#[test]
fn a_code_holds_at_most_a_thousand_paths() {
    let b = Batches::default();
    assert_eq!(
        b.add(None, me(), paths(1001), 0).unwrap_err().code,
        "BAD_REQUEST"
    );
    let code = b.add(None, me(), paths(600), 0).unwrap();
    assert_eq!(
        b.add(Some(&code), me(), paths(401), 0).unwrap_err().code,
        "BAD_REQUEST"
    );
    assert_eq!(b.add(Some(&code), me(), paths(400), 0).unwrap(), code);
    assert_eq!(b.take(&code, &me(), 0).unwrap().len(), 1000);
}

#[test]
fn an_unknown_code_is_gone() {
    let b = Batches::default();
    assert_eq!(
        b.add(Some("nope"), me(), paths(1), 0).unwrap_err().code,
        "BATCH_GONE"
    );
    assert_eq!(b.take("nope", &me(), 0).unwrap_err().code, "BATCH_GONE");
}
