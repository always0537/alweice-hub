use super::*;

fn parsed(records: &[&str], is_cut: bool) -> AllCounted {
    let ended = if is_cut { "" } else { "\0" };
    let bytes = (records.join("\0") + ended).into_bytes();
    parse(&Output { bytes, is_cut }).unwrap()
}

fn lines(added: u64, removed: u64) -> Lines {
    Lines {
        added: Some(added),
        removed: Some(removed),
    }
}

#[test]
fn a_rename_has_its_old_name_first() {
    let read = parsed(
        &[
            ":100644 100644 aaa bbb R090",
            "old.txt",
            "new.txt",
            ":100644 100644 aaa bbb M",
            "a b.bin",
            ":160000 160000 aaa bbb M",
            "sub",
            "3\t1\t",
            "old.txt",
            "new.txt",
            "-\t-\ta b.bin",
            "1\t1\tsub",
        ],
        false,
    );
    let file = |path: &str, from: Option<&str>, change, is_submodule, lines| Counted {
        path: path.to_string(),
        from: from.map(str::to_string),
        change,
        is_submodule,
        lines,
    };
    let none = Lines::default();
    assert_eq!(
        read.files,
        [
            file(
                "new.txt",
                Some("old.txt"),
                Change::Renamed,
                false,
                lines(3, 1)
            ),
            file("a b.bin", None, Change::Modified, false, none),
            file("sub", None, Change::Modified, true, none),
        ]
    );
}

#[test]
fn nothing_changed() {
    let output = Output {
        bytes: Vec::new(),
        is_cut: false,
    };
    assert_eq!(parse(&output).unwrap().files, []);
}

#[test]
fn a_file_with_only_another_time_did_not_change() {
    let records = [
        ":100644 100644 aaa 000 M",
        "touched.txt",
        ":100644 100755 aaa aaa M",
        "runs.sh",
        "0\t0\truns.sh",
    ];
    let files = parsed(&records, false).files;
    let paths: Vec<_> = files.iter().map(|file| &*file.path).collect();
    assert_eq!(paths, ["runs.sh"]);
}

#[test]
fn a_file_whose_count_is_cut_off_stays() {
    let records = [":100644 100644 aaa bbb M", "a.txt", "3\t1\ta."];
    let read = parsed(&records, true);
    assert!(read.is_cut);
    assert_eq!(read.files.len(), 1);
    assert_eq!(read.files[0].lines, Lines::default());
}
