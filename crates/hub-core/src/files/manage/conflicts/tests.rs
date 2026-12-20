use std::fs;

use serde_json::json;

use super::*;

fn file(rel: &str) -> Incoming {
    Incoming {
        rel: rel.into(),
        is_dir: false,
    }
}

fn dir(rel: &str) -> Incoming {
    Incoming {
        rel: rel.into(),
        is_dir: true,
    }
}

fn conflict(rel: &str, existing: Kind, incoming: Kind) -> Conflict {
    Conflict {
        rel: rel.into(),
        existing,
        incoming,
    }
}

/// A destination holding `a.txt`, `b.txt` (files), `c`, `d` (folders) and `d/sub/x.txt`.
fn dest() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("a.txt"), b"a").unwrap();
    fs::write(t.path().join("b.txt"), b"b").unwrap();
    fs::create_dir(t.path().join("c")).unwrap();
    fs::create_dir_all(t.path().join("d/sub")).unwrap();
    fs::write(t.path().join("d/sub/x.txt"), b"x").unwrap();
    t
}

#[test]
fn file_and_folder_meetings_are_conflicts() {
    let t = dest();
    let found = find(
        t.path(),
        &[
            file("a.txt"),
            dir("b.txt"),
            file("c"),
            file("new.txt"),
            dir("newdir"),
        ],
    );
    assert_eq!(
        found,
        vec![
            conflict("a.txt", Kind::File, Kind::File),
            conflict("b.txt", Kind::File, Kind::Dir),
            conflict("c", Kind::Dir, Kind::File),
        ]
    );
}

#[test]
fn folders_merge_and_compare_below() {
    let t = dest();
    let found = find(
        t.path(),
        &[
            dir("d"),
            dir("d/sub"),
            file("d/sub/x.txt"),
            file("d/sub/y.txt"),
        ],
    );
    assert_eq!(found, vec![conflict("d/sub/x.txt", Kind::File, Kind::File)]);
}

#[test]
fn nothing_under_a_conflict_is_listed() {
    let t = dest();
    // `c` is a folder there and a file here; `a.txt` is a file there and a folder here.
    let found = find(t.path(), &[dir("a.txt"), file("a.txt/inner"), file("c")]);
    assert_eq!(
        found,
        vec![
            conflict("a.txt", Kind::File, Kind::Dir),
            conflict("c", Kind::Dir, Kind::File),
        ]
    );
}

#[test]
fn a_folder_left_out_of_items_still_meets_a_file() {
    let t = tempfile::tempdir().unwrap();
    fs::write(t.path().join("shots"), b"file").unwrap();
    let found = find(t.path(), &[file("shots/a.png")]);
    assert_eq!(found, vec![conflict("shots", Kind::File, Kind::Dir)]);
    assert_eq!(
        serde_json::to_value(&found[0]).unwrap(),
        json!({"rel": "shots", "existing": "file", "incoming": "dir"})
    );
}

#[test]
fn each_rel_is_reported_once() {
    let t = dest();
    let found = find(t.path(), &[file("a.txt"), file("a.txt")]);
    assert_eq!(found, vec![conflict("a.txt", Kind::File, Kind::File)]);
}

#[test]
fn existing_kind_reads_what_is_there() {
    let t = dest();
    assert_eq!(existing_kind(&t.path().join("none")), None);
    assert_eq!(existing_kind(&t.path().join("c")), Some(Kind::Dir));
    assert_eq!(existing_kind(&t.path().join("a.txt")), Some(Kind::File));
}

#[cfg(unix)]
#[test]
fn existing_kind_follows_a_link_to_a_folder() {
    let t = dest();
    std::os::unix::fs::symlink(t.path().join("c"), t.path().join("to-c")).unwrap();
    std::os::unix::fs::symlink(t.path().join("none"), t.path().join("broken")).unwrap();
    assert_eq!(existing_kind(&t.path().join("to-c")), Some(Kind::Dir));
    assert_eq!(existing_kind(&t.path().join("broken")), Some(Kind::File));
}

#[test]
fn answers_parse() {
    let parsed = parse_answers(&json!({"a": "replace", "b/c": "keep", "d": "skip"})).unwrap();
    assert_eq!(parsed.len(), 3);
    assert_eq!(parsed["a"], Answer::Replace);
    assert_eq!(parsed["b/c"], Answer::Keep);
    assert_eq!(parsed["d"], Answer::Skip);
    for bad in [
        json!([]),
        json!({"a": "overwrite"}),
        json!({"a": 1}),
        json!("replace"),
    ] {
        assert_eq!(
            parse_answers(&bad).unwrap_err().code,
            "BAD_REQUEST",
            "{bad}"
        );
    }
}
