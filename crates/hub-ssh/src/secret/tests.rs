use super::*;

#[test]
fn debug_never_shows_the_password() {
    let secret = Secret::new("hunter2".to_string());
    assert_eq!(format!("{secret:?}"), "Secret(***)");
    assert_eq!(format!("{:?}", Some(&secret)), "Some(Secret(***))");
}
