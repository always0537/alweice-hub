use std::cmp::Ordering;

use super::list::{Entry, Kind, natural, order};

fn sorted(names: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = names.iter().map(|s| s.to_string()).collect();
    v.sort_by(|a, b| natural(a, b));
    v
}

#[test]
fn natural_order_ignores_case_and_reads_numbers() {
    assert_eq!(
        sorted(&["file10", "file2", "File1", "a", "B", "file01"]),
        ["a", "B", "File1", "file01", "file2", "file10"]
    );
    assert_eq!(sorted(&["beta", "Alpha"]), ["Alpha", "beta"]);
    assert_eq!(
        sorted(&["v1.10", "v1.9", "v1.9.1", "v1"]),
        ["v1", "v1.9", "v1.9.1", "v1.10"]
    );
    assert_eq!(sorted(&["a.txt", "a1", "a"]), ["a", "a.txt", "a1"]);
}

#[test]
fn equal_names_keep_one_order() {
    assert_eq!(natural("file01", "file1"), Ordering::Less);
    assert_eq!(natural("file1", "file01"), Ordering::Greater);
    assert_eq!(sorted(&["file1", "file01"]), ["file01", "file1"]);
    assert_eq!(sorted(&["a", "A"]), ["A", "a"]);
    assert_eq!(natural("same", "same"), Ordering::Equal);
}

#[test]
fn numbers_longer_than_any_integer_still_compare() {
    let big = "9".repeat(40);
    let bigger = format!("1{}", "0".repeat(40));
    assert_eq!(
        natural(&format!("x{big}"), &format!("x{bigger}")),
        Ordering::Less
    );
    assert_eq!(natural("x007", "x7"), Ordering::Less);
    assert_eq!(natural("x007", "x8"), Ordering::Less);
}

#[test]
fn folders_come_first() {
    let e = |name: &str, kind| Entry {
        name: name.to_string(),
        kind,
        hidden: false,
    };
    let mut v = [
        e("a.txt", Kind::File),
        e("zeta", Kind::Dir),
        e("Alpha", Kind::Dir),
        e("B.md", Kind::File),
    ];
    v.sort_by(order);
    let names: Vec<&str> = v.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["Alpha", "zeta", "a.txt", "B.md"]);
}

#[test]
fn a_probe_never_reads_a_network_path() {
    use std::cell::RefCell;
    use std::path::PathBuf;

    use super::stat::stat_paths;

    let home = tempfile::tempdir().unwrap();
    let local = hub_platform::fs_roots()[0].join("x");
    let paths = [
        "\\\\server\\share\\x".to_string(),
        "//server/share/x".to_string(),
        local.to_string_lossy().into_owned(),
    ];
    let read: RefCell<Vec<PathBuf>> = RefCell::default();
    let fake = |p: &std::path::Path| {
        read.borrow_mut().push(p.to_path_buf());
        Err(std::io::Error::from(std::io::ErrorKind::NotFound))
    };

    let items = stat_paths(&paths, true, home.path(), fake);
    assert!(items.iter().all(|i| i.kind == "missing"), "{items:?}");
    assert_eq!(*read.borrow(), std::slice::from_ref(&local));

    read.borrow_mut().clear();
    let items = stat_paths(&paths, false, home.path(), fake);
    assert_eq!(items.len(), 3);
    let read = read.borrow();
    assert!(read.len() >= 2, "{read:?}");
    assert!(read.iter().any(|p| p.to_string_lossy().contains("server")));
}

#[test]
fn stat_keeps_the_order_and_marks_what_it_cannot_read() {
    use super::stat::stat_paths;

    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("a.txt"), b"abc").unwrap();
    let paths = [
        "relative/x".to_string(),
        "~/a.txt".to_string(),
        "~".to_string(),
        "~/gone".to_string(),
    ];
    let items = stat_paths(&paths, false, home.path(), |p| std::fs::metadata(p));
    let kinds: Vec<&str> = items.iter().map(|i| i.kind).collect();
    assert_eq!(kinds, ["missing", "file", "dir", "missing"]);
    assert_eq!(items[0].path, "relative/x");
    assert_eq!(
        items[1].path,
        hub_platform::normalize_dir("~/a.txt", home.path())
            .unwrap()
            .to_string_lossy()
    );
    assert_eq!(items[1].size, Some(3));
    assert!(items[1].mtime.unwrap() > 0);
    assert_eq!(items[2].size, None);
    assert!(items[2].mtime.is_some());
    assert_eq!((items[3].size, items[3].mtime), (None, None));
}
