use super::*;

fn output(records: &[&str], is_cut: bool) -> Output {
    let ended = if is_cut { "" } else { "\0" };
    Output {
        bytes: (records.join("\0") + ended).into_bytes(),
        is_cut,
    }
}

fn tracked(path: &str, from: Option<&str>, change: Change) -> Tracked {
    Tracked {
        path: path.to_string(),
        from: from.map(str::to_string),
        change,
        is_conflicted: false,
    }
}

const REST: &str = "N... 100644 100644 100644 aaa bbb";

#[test]
fn every_kind_of_record() {
    let read = parse(&output(
        &[
            "# branch.oid 0123456789",
            "# branch.head fix/login",
            &format!("1 .M {REST} a b.txt"),
            &format!("1 D. {REST} gone.txt"),
            &format!("2 R. {REST} R100 new name.txt"),
            "old name.txt",
            &format!("2 C. {REST} C100 copy.txt"),
            "a b.txt",
            "u UU N... 100644 100644 100644 100644 aaa bbb ccc both.txt",
            "? 新 檔.txt",
        ],
        false,
    ));
    let expected = Status {
        head: Some("0123456789".to_string()),
        branch: Some("fix/login".to_string()),
        tracked: vec![
            tracked("a b.txt", None, Change::Modified),
            tracked("gone.txt", None, Change::Deleted),
            tracked("new name.txt", Some("old name.txt"), Change::Renamed),
            tracked("copy.txt", None, Change::Added),
            Tracked {
                is_conflicted: true,
                ..tracked("both.txt", None, Change::Modified)
            },
        ],
        untracked: vec!["新 檔.txt".to_string()],
        is_cut: false,
    };
    assert_eq!(read, Some(expected));
}

#[test]
fn neither_a_commit_nor_a_branch() {
    let heads = ["# branch.oid (initial)", "# branch.head (detached)"];
    assert_eq!(parse(&output(&heads, false)), Some(Status::default()));
}

#[test]
fn what_is_cut_short_is_left_out() {
    let renamed = format!("2 R. {REST} R100 new.txt");
    let read = parse(&output(&["? a.txt", &renamed, "ol"], true)).unwrap();
    assert_eq!((read.untracked.len(), read.tracked.len()), (1, 0));
    assert!(read.is_cut);
}

#[test]
fn both_letters_make_one_change() {
    for (letters, change) in [
        (".M", Change::Modified),
        ("MM", Change::Modified),
        (".T", Change::Modified),
        ("DA", Change::Modified),
        ("A.", Change::Added),
        ("AM", Change::Added),
        (".A", Change::Added),
        ("D.", Change::Deleted),
        (".D", Change::Deleted),
        ("MD", Change::Deleted),
    ] {
        assert_eq!(change_from_head(letters), Some(change), "{letters}");
    }
}
