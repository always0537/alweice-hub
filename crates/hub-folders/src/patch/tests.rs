use serde_json::json;

use super::*;

fn shown(patch: &str, path: &str, from: Option<&str>) -> Vec<String> {
    let rows = rows_of(patch.as_bytes(), path, from).into_iter();
    rows.map(|row| {
        let number = |n: Option<u64>| n.map_or("-".to_string(), |n| n.to_string());
        let numbers = row.numbers.map(|n| (number(n.old), number(n.new)));
        let (old, new) = numbers.unwrap_or_default();
        format!("{:?} {old} {new} {}", row.kind, row.text)
    })
    .collect()
}

#[test]
fn rows_have_the_numbers_of_both_sides() {
    let patch = "diff --git a/a.txt b/a.txt\n\
        index aaa..bbb 100644\n\
        --- a/a.txt\n\
        +++ b/a.txt\n\
        @@ -8,4 +8,4 @@ fn login()\n open()\n--- a/a.txt\n+++ b/x\n\n last\n\
        \\ No newline at end of file\n\
        @@ -20 +20,2 @@\n-old\n\
        \\ No newline at end of file\n\
        +new\r\n+two\n";
    assert_eq!(
        shown(patch, "a.txt", None),
        [
            "Gap   @@ -8,4 +8,4 @@ fn login()",
            "Ctx 8 8 open()",
            "Del 9 - -- a/a.txt",
            "Add - 9 ++ b/x",
            "Ctx 10 10 ",
            "Ctx 11 11 last",
            "Gap   @@ -20 +20,2 @@",
            "Del 20 - old",
            "Add - 20 new\r",
            "Add - 21 two",
        ]
    );
}

#[test]
fn only_the_file_asked_for() {
    let patch = "diff --git a/a b/a\n\
        deleted file mode 100644\n--- a/a\n+++ /dev/null\n@@ -1 +0,0 @@\n-old\n\
        diff --git a/a/b.txt b/a/b.txt\n\
        new file mode 100644\n--- /dev/null\n+++ b/a/b.txt\n@@ -0,0 +1 @@\n+new\n\
        diff --git a/a/other c b/a/other c\n\
        new file mode 100644\n--- /dev/null\n+++ b/a/other c\t\n@@ -0,0 +1 @@\n+other\n";
    let old = ["Gap   @@ -1 +0,0 @@", "Del 1 - old"];
    let new = ["Gap   @@ -0,0 +1 @@", "Add - 1 new"];
    let other = ["Gap   @@ -0,0 +1 @@", "Add - 1 other"];
    assert_eq!(shown(patch, "a", None), old);
    assert_eq!(shown(patch, "a/b.txt", None), new);
    assert_eq!(shown(patch, "a/b.txt", Some("a")), [old, new].concat());
    assert_eq!(shown(patch, "a/other c", None), other);
}

#[test]
fn names_as_git_writes_them() {
    for (name, written) in [
        ("a 中.txt", "b/a 中.txt"),
        ("say \"hi\"\\.txt", r#""b/say \"hi\"\\.txt""#),
        ("tab\there\u{1}", r#""b/tab\there\001""#),
    ] {
        assert_eq!(name_in_header("b/", name), written);
    }
}

#[test]
fn a_new_file_looks_as_git_shows_one() {
    assert_eq!(rows_of_new_file(&[]), []);
    let one = json!(rows_of_new_file(&[b"x"]));
    assert_eq!(one[0], json!({ "kind": "gap", "text": "@@ -0,0 +1 @@" }));
    let two = json!(rows_of_new_file(&[b"x", b"\xff"]));
    let last = json!({ "kind": "add", "text": "\u{fffd}", "old": null, "new": 2 });
    assert_eq!(
        (&two[0]["text"], &two[2]),
        (&json!("@@ -0,0 +1,2 @@"), &last)
    );
}
