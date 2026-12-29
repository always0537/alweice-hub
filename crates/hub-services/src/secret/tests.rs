use super::*;

#[test]
fn a_secret_is_not_printed() {
    assert_eq!(
        format!("{:?}", Some(Secret("abc".to_string()))),
        "Some(<hidden>)"
    );
}
