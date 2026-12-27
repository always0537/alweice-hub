use super::clean_email;

#[test]
fn clean_email_rules() {
    assert_eq!(clean_email(" a@b.com "), Some("a@b.com".to_string()));
    let longest = "a".repeat(308) + "@example.com";
    assert_eq!(longest.chars().count(), 320);
    assert_eq!(clean_email(&longest), Some(longest.clone()));

    let too_long = "a".repeat(309) + "@example.com";
    for raw in [
        "",
        "   ",
        "ab.com",
        "a@b",
        "a@b.com\n x",
        "a@b\tc.com",
        "a@b.com\u{7}",
        "a@b\u{85}.com",
        too_long.as_str(),
    ] {
        assert_eq!(clean_email(raw), None, "{raw:?}");
    }
}
