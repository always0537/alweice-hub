//! Relative paths, compared as text.

use super::relative_to;

#[test]
fn relative_paths() {
    assert_eq!(
        relative_to("C:\\work\\proj\\a\\b.txt", "C:\\work\\proj").as_deref(),
        Some("a/b.txt")
    );
    assert_eq!(
        relative_to("c:/work/proj/a.txt", "C:\\work\\proj").as_deref(),
        Some("a.txt")
    );
    assert_eq!(relative_to("C:\\work\\proj", "C:\\work\\proj"), None);
    assert_eq!(relative_to("D:\\x.txt", "C:\\work\\proj"), None);
}
