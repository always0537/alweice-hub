use super::{encode_name, root_name};

#[test]
fn names_keep_only_unreserved_bytes_as_they_are() {
    assert_eq!(encode_name("Report-1_a.b~c.txt"), "Report-1_a.b~c.txt");
    assert_eq!(encode_name("a b"), "a%20b");
    assert_eq!(encode_name("v2#1"), "v2%231");
    assert_eq!(encode_name("100%"), "100%25");
    assert_eq!(
        encode_name("報告 v2#1.md"),
        "%E5%A0%B1%E5%91%8A%20v2%231.md"
    );
    assert_eq!(encode_name("😀.png"), "%F0%9F%98%80.png");
    assert_eq!(encode_name("a'b\"c;d"), "a%27b%22c%3Bd");
}

#[test]
fn a_root_is_named_after_its_drive_or_share() {
    assert_eq!(root_name("/"), "root");
    assert_eq!(root_name("C:\\"), "C");
    assert_eq!(root_name("\\\\nas\\docs\\"), "docs");
}
