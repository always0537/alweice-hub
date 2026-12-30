use super::*;

#[test]
fn paths_that_lead_out() {
    for path in ["a.txt", "a/b c/..d", ":(top)x", "*", "中/x:y"] {
        assert!(is_inside(path), "{path}");
    }
    for path in [
        "",
        ".",
        "..",
        "a/../b",
        "a\\..\\b",
        "/a",
        "\\a",
        "\\\\srv\\a",
        "C:\\a",
        "c:a",
        "a//b",
        "a/",
        "a\0b",
    ] {
        assert!(!is_inside(path), "{path:?}");
    }
}
