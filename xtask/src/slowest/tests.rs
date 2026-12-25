use super::*;

fn tests(times: &[u64]) -> Vec<Test> {
    times
        .iter()
        .enumerate()
        .map(|(i, &ms)| Test {
            name: format!("t{i}"),
            location: "here".to_string(),
            ms,
        })
        .collect()
}

fn names(times: &[u64]) -> Vec<String> {
    slowest(&tests(times))
        .iter()
        .map(|t| t.name.clone())
        .collect()
}

#[test]
fn slowest_ten_longest_first() {
    assert_eq!(
        names(&[5, 12, 1, 9, 3, 11, 7, 2, 10, 4, 8, 6]),
        ["t1", "t5", "t8", "t3", "t10", "t6", "t11", "t0", "t9", "t4"]
    );
}

#[test]
fn fewer_than_ten_lists_all() {
    assert_eq!(names(&[1, 3, 2]), ["t1", "t2", "t0"]);
    assert!(names(&[]).is_empty());
}

#[test]
fn equal_times_keep_their_order() {
    assert_eq!(names(&[5, 7, 5, 7, 5]), ["t1", "t3", "t0", "t2", "t4"]);
}
