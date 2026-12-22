use super::*;

fn lines(paths: &[PathBuf]) -> Vec<PlanLine> {
    let mut out = Vec::new();
    walk_plan(
        paths,
        |_| true,
        |line| {
            out.push(line);
            true
        },
    )
    .unwrap_or_else(|_| panic!("the reader never goes away here"));
    out
}

#[test]
fn a_plan_counts_files_and_links_but_not_folders_or_errors() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::write(root.join("sub/a.bin"), b"12345").unwrap();
    fs::write(root.join("b.bin"), b"12").unwrap();
    let got = lines(&[root.clone(), t.path().join("gone")]);
    let PlanLine::Tops(tops) = &got[0] else {
        panic!("{got:?}")
    };
    assert_eq!(tops[0].kind, Some(TransferKind::Dir));
    assert_eq!(tops[0].trash, Some(true));
    assert_eq!(tops[1].error.as_ref().unwrap().code, ItemCode::ItemGone);
    let rels: Vec<_> = got[1..got.len() - 1]
        .iter()
        .map(|l| match l {
            PlanLine::Item(i) => (i.top, i.rel.as_str(), i.kind),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        rels,
        vec![
            (0, "", Some(TransferKind::Dir)),
            (0, "b.bin", Some(TransferKind::File)),
            (0, "sub", Some(TransferKind::Dir)),
            (0, "sub/a.bin", Some(TransferKind::File)),
        ]
    );
    assert_eq!(got.last(), Some(&PlanLine::End { files: 2, bytes: 7 }));
}

#[test]
fn the_walk_stops_when_the_reader_goes_away() {
    let t = tempfile::tempdir().unwrap();
    for i in 0..10 {
        fs::write(t.path().join(format!("{i}.txt")), b"x").unwrap();
    }
    let mut sent = 0;
    let done = walk_plan(
        &[t.path().to_path_buf()],
        |_| true,
        |_| {
            sent += 1;
            sent < 3
        },
    );
    assert!(done.is_err());
    assert_eq!(sent, 3);
}

#[test]
fn lines_are_sent_in_the_shapes_of_i1() {
    let tops = PlanLine::Tops(vec![Top {
        path: "/x/gone".into(),
        name: "gone".into(),
        kind: None,
        trash: None,
        error: Some(ItemError::gone()),
    }]);
    assert_eq!(
        serde_json::to_value(&tops).unwrap(),
        serde_json::json!({"top": [{"path": "/x/gone", "name": "gone",
            "error": {"code": "ITEM_GONE", "message": "This item is no longer here."}}]})
    );
    let mut dir = PlanItem::new(0, String::new());
    dir.kind = Some(TransferKind::Dir);
    dir.mtime = Some(5);
    dir.mode = Some(None);
    assert_eq!(
        serde_json::to_value(PlanLine::Item(dir)).unwrap(),
        serde_json::json!({"top": 0, "rel": "", "kind": "dir", "mtime": 5, "mode": null})
    );
    assert_eq!(
        serde_json::to_value(PlanLine::End { files: 1, bytes: 2 }).unwrap(),
        serde_json::json!({"end": true, "files": 1, "bytes": 2})
    );
}

fn bytes_of(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

fn append(path: &Path, more: &[u8]) {
    use std::io::Write;
    let mut f = fs::OpenOptions::new().append(true).open(path).unwrap();
    f.write_all(more).unwrap();
}

#[tokio::test]
async fn a_read_ends_in_an_error_when_the_file_changed() {
    use futures_util::StreamExt;
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("a.bin");
    fs::write(&f, bytes_of(200 * 1024)).unwrap();
    let mut reading = open_read(&f, 0).await.unwrap();
    assert_eq!(reading.size, 200 * 1024);
    let first = reading.body.next().await.unwrap();
    assert!(first.is_ok());
    append(&f, &[1; 10]);
    let mut rest = Vec::new();
    while let Some(item) = reading.body.next().await {
        rest.push(item);
    }
    assert!(rest.last().unwrap().is_err(), "{rest:?}");
    assert!(rest[..rest.len() - 1].iter().all(Result::is_ok));
}

/// Written in place after it was opened, its length the same: the body stops short of it, as one
/// that is whole would be taken for the file.
#[tokio::test]
async fn a_changed_file_never_gives_all_its_bytes() {
    use futures_util::StreamExt;
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("a.bin");
    for (len, offset) in [(200 * 1024, 0), (200 * 1024, 1000), (10, 0)] {
        fs::write(&f, bytes_of(len)).unwrap();
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        let file = fs::File::options().write(true).open(&f).unwrap();
        file.set_modified(then).unwrap();
        drop(file);
        let reading = open_read(&f, offset).await.unwrap();
        fs::write(&f, vec![7; len]).unwrap();
        let items: Vec<_> = reading.body.collect().await;
        let (last, pieces) = items.split_last().unwrap();
        assert!(last.is_err());
        let got: usize = pieces.iter().map(|p| p.as_ref().unwrap().len()).sum();
        assert!(got < len - offset as usize, "{got} of {len} from {offset}");
    }
}

#[tokio::test]
async fn a_read_of_an_unchanged_file_ends_well() {
    use futures_util::StreamExt;
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("a.bin");
    let want = bytes_of(200 * 1024);
    fs::write(&f, &want).unwrap();
    for offset in [0u64, 1000, 200 * 1024] {
        let reading = open_read(&f, offset).await.unwrap();
        let items: Vec<_> = reading.body.collect().await;
        let mut got = Vec::new();
        for item in items {
            got.extend_from_slice(&item.unwrap());
        }
        assert_eq!(got, want[offset as usize..]);
    }
}

#[tokio::test]
async fn reading_past_the_end_a_folder_or_nothing_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("a.bin");
    fs::write(&f, b"abc").unwrap();
    let e = open_read(&f, 4).await.err().unwrap();
    assert_eq!((e.status.as_u16(), e.code), (416, "RANGE_NOT_SATISFIABLE"));
    let e = open_read(t.path(), 0).await.err().unwrap();
    assert_eq!((e.status.as_u16(), e.code), (400, "NOT_A_FILE"));
    let e = open_read(&t.path().join("gone"), 0).await.err().unwrap();
    assert_eq!((e.status.as_u16(), e.code), (404, "ITEM_GONE"));
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[tokio::test]
async fn a_hash_is_of_the_whole_file() {
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("a.bin");
    let want = bytes_of(1024 * 1024);
    fs::write(&f, &want).unwrap();
    let got = hash(&f).await.unwrap();
    assert_eq!(got.sha256, sha256_hex(&want));
    assert_eq!(got.size, want.len() as u64);
    assert_eq!(
        got.mtime,
        crate::files::millis(fs::metadata(&f).unwrap().modified())
    );
}

#[tokio::test]
async fn a_hash_of_a_file_that_changed_is_changed() {
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("a.bin");
    fs::write(&f, bytes_of(1024 * 1024)).unwrap();
    let at = f.clone();
    let e = hash_with(&f, move || append(&at, &[1; 10]))
        .await
        .unwrap_err();
    assert_eq!((e.status.as_u16(), e.code), (409, "CHANGED"));
}
