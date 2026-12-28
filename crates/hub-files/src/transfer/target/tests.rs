use hub_base::clock::ManualClock;

use super::*;

const NOW: i64 = 1_800_000_000;

fn db() -> (tempfile::TempDir, Db) {
    let dir = tempfile::tempdir().unwrap();
    let conn = crate::store::open(dir.path()).unwrap();
    (dir, Db::new(conn))
}

async fn placed_ids(db: &Db) -> Vec<String> {
    db.call(|c| {
        let mut stmt = c.prepare("SELECT id FROM transfer_placed ORDER BY id")?;
        stmt.query_map([], |r| r.get(0))?.collect()
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn the_cleanup_drops_rows_over_8_days_old() {
    let (_dir, db) = db();
    let eight_days = 8 * 24 * 3600;
    let rows = [
        ("01JF0000000000000000000000-1", NOW - eight_days - 1),
        ("01JF0000000000000000000000-2", NOW - eight_days),
        ("01JF0000000000000000000000-3", NOW),
    ];
    db.call(move |c| {
        for (id, at) in rows {
            c.execute(
                "INSERT INTO transfer_placed (id, path, sha256, at) VALUES (?1, '/x', '', ?2)",
                rusqlite::params![id, at * 1000],
            )?;
        }
        Ok(())
    })
    .await
    .unwrap();
    let clock = ManualClock::new(NOW);
    assert_eq!(cleanup_placed(&db, &clock).await.unwrap(), 1);
    assert_eq!(
        placed_ids(&db).await,
        vec![
            "01JF0000000000000000000000-2".to_string(),
            "01JF0000000000000000000000-3".to_string()
        ]
    );
}

const ID: &str = "01JF0000000000000000000000-17";

fn id() -> FileId {
    FileId::parse(ID).unwrap()
}

#[test]
fn a_file_id_is_a_ulid_and_a_number() {
    assert_eq!(FileId::parse(ID).unwrap().as_str(), ID);
    for bad in [
        "../x",
        "abc-1",
        "01JF0000000000000000000000",
        "01JF0000000000000000000000-",
        "01JF0000000000000000000000-1a",
        "01JF0000000000000000000000-+1",
        "01JF0000000000000000000000-1-2",
        "01JF0000000000000000000000-99999999999999999999999",
        "",
    ] {
        assert!(FileId::parse(bad).is_none(), "{bad}");
    }
}

#[test]
fn a_part_is_named_by_the_file_and_its_id() {
    let dest = Path::new("/in/data/a.png");
    assert_eq!(
        part_path(&id(), dest).unwrap(),
        Path::new("/in/data").join(format!(".a.png.alweice-part-{ID}"))
    );
}

fn check_body(items: usize) -> Map<String, Value> {
    let items: Vec<Value> = (0..items)
        .map(|i| json!({"rel": format!("f{i}"), "kind": "file"}))
        .collect();
    json!({"dest": "/in", "items": items})
        .as_object()
        .unwrap()
        .clone()
}

#[test]
fn a_check_takes_at_most_5000_items() {
    let (dest, items) = parse_check(&check_body(5000)).unwrap();
    assert_eq!(dest, "/in");
    assert_eq!(items.len(), 5000);
    let e = parse_check(&check_body(5001)).unwrap_err();
    assert_eq!((e.status, e.code), (StatusCode::BAD_REQUEST, "BAD_REQUEST"));
}

#[test]
fn a_check_item_needs_a_path_under_the_folder_and_a_kind() {
    let parsed = parse_check(
        json!({"dest": "/in", "items": [
            {"rel": "d", "kind": "dir"},
            {"rel": "d/f", "kind": "file"},
            {"rel": "d/l", "kind": "link"},
        ]})
        .as_object()
        .unwrap(),
    )
    .unwrap();
    let kinds: Vec<TransferKind> = parsed.1.iter().map(|i| i.kind).collect();
    assert_eq!(
        kinds,
        vec![TransferKind::Dir, TransferKind::File, TransferKind::Link]
    );
    for item in [
        json!({"rel": "a//b", "kind": "file"}),
        json!({"rel": "./a", "kind": "file"}),
        json!({"rel": "a/..", "kind": "file"}),
        json!({"rel": "", "kind": "file"}),
        json!({"rel": "a", "kind": "fifo"}),
        json!({"rel": "a", "kind": "File"}),
        json!({"rel": "a"}),
    ] {
        let body = json!({"dest": "/in", "items": [item]});
        let e = parse_check(body.as_object().unwrap()).unwrap_err();
        assert_eq!(e.code, "BAD_REQUEST", "{item}");
    }
}

fn sha_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A body whose chunks come from the test.
fn fed() -> (
    tokio::sync::mpsc::UnboundedSender<io::Result<Bytes>>,
    impl Stream<Item = io::Result<Bytes>> + Send + Unpin,
) {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    (tx, tokio_stream_of(rx))
}

fn tokio_stream_of(
    rx: tokio::sync::mpsc::UnboundedReceiver<io::Result<Bytes>>,
) -> impl Stream<Item = io::Result<Bytes>> + Send + Unpin {
    Box::pin(futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    }))
}

async fn eventually_len(part: &Path, want: u64) {
    for _ in 0..500 {
        if fs::metadata(part).is_ok_and(|m| m.len() == want) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the part never got to {want} bytes");
}

#[tokio::test]
async fn a_later_writer_stops_the_one_before_and_writes_on_after_it() {
    let t = tempfile::tempdir().unwrap();
    let part = part_path(&id(), &t.path().join("f.bin")).unwrap();
    let parts = Arc::new(Parts::default());

    let (first_tx, first_body) = fed();
    let first = {
        let (parts, part) = (parts.clone(), part.clone());
        tokio::spawn(async move { parts.write(&id(), &part, 0, first_body).await })
    };
    first_tx.send(Ok(Bytes::from_static(b"aaa"))).unwrap();
    eventually_len(&part, 3).await;

    let (second_tx, second_body) = fed();
    let second = {
        let (parts, part) = (parts.clone(), part.clone());
        tokio::spawn(async move { parts.write(&id(), &part, 3, second_body).await })
    };
    // The first writer is stopped before the second writes anything, and what it still sends
    // goes nowhere.
    assert_eq!(first.await.unwrap().unwrap(), 3);
    let _ = first_tx.send(Ok(Bytes::from_static(b"ccc")));
    second_tx.send(Ok(Bytes::from_static(b"bbb"))).unwrap();
    drop(second_tx);
    assert_eq!(second.await.unwrap().unwrap(), 6);
    assert_eq!(fs::read(&part).unwrap(), b"aaabbb");

    let turn = parts.take(&id()).await;
    let hashed = turn.hashed.clone().unwrap();
    assert_eq!(hashed.len, 6);
    let digest: String = hashed
        .sha
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(digest, sha_hex(b"aaabbb"));
}

#[tokio::test]
async fn a_writer_at_the_wrong_offset_writes_nothing() {
    let t = tempfile::tempdir().unwrap();
    let part = part_path(&id(), &t.path().join("f.bin")).unwrap();
    fs::write(&part, b"12345").unwrap();
    let parts = Parts::default();
    let body = futures_util::stream::iter([Ok(Bytes::from_static(b"x"))]);
    match parts.write(&id(), &part, 2, body).await {
        Err(WriteError::Offset(5)) => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(fs::read(&part).unwrap(), b"12345");
}

#[tokio::test]
async fn a_writer_without_the_hash_reads_the_part_again() {
    let t = tempfile::tempdir().unwrap();
    let part = part_path(&id(), &t.path().join("f.bin")).unwrap();
    // As after a restart: the part is there, the hash of it is not.
    fs::write(&part, b"hello ").unwrap();
    let parts = Parts::default();
    let body = futures_util::stream::iter([Ok(Bytes::from_static(b"world"))]);
    assert_eq!(parts.write(&id(), &part, 6, body).await.unwrap(), 11);
    let turn = parts.take(&id()).await;
    let hashed = turn.hashed.clone().unwrap();
    let digest: String = hashed
        .sha
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(digest, sha_hex(b"hello world"));
}
