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
