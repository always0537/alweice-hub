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

mod of_the_state {
    use axum::http::{HeaderValue, Method, header};
    use hub_base::BaseHooks;
    use hub_base::guard::{check_request, is_upload_request};
    use hub_base::paths::PathRules;

    use super::*;
    use crate::rig::{
        Answer, Rig, body, browser, eventually, mtime_of, names_in, query, stalled_after, text,
        upload_headers,
    };
    use crate::transfer::{FILE_PATH, PART_PATH};

    const MTIME: i64 = 1_766_205_600_000;

    fn numbered(number: u32) -> String {
        format!("01JF0000000000000000000000-{number}")
    }

    fn bytes(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    fn part_of(id: &str, dest: &Path) -> PathBuf {
        part_path(&FileId::parse(id).unwrap(), dest).unwrap()
    }

    fn parts_kept(rig: &Rig) -> usize {
        rig.state.files.transfer_parts.by_id.lock().unwrap().len()
    }

    async fn put_part_of(rig: &Rig, dest: &Path, headers: HeaderMap, body: Body) -> Answer {
        let query = query(&[("id", ID), ("dest", &text(dest)), ("offset", "0")]);
        Answer::of(put_part(rig.state(), browser(), headers, query, body).await).await
    }

    async fn write_whole_part(rig: &Rig, dest: &Path, data: &[u8]) {
        let r = put_part_of(rig, dest, upload_headers(data.len()), data.to_vec().into()).await;
        assert_eq!(r.json(), json!({ "length": data.len() }));
    }

    async fn length_of_part(rig: &Rig, dest: &Path) -> Value {
        let query = query(&[("id", ID), ("dest", &text(dest))]);
        let answer = get_part(rig.state(), browser(), HeaderMap::new(), query).await;
        Answer::of(answer).await.json()
    }

    async fn finished(rig: &Rig, asked: &Value) -> Answer {
        let answer = post_finish(rig.state(), browser(), HeaderMap::new(), body(asked)).await;
        Answer::of(answer).await
    }

    async fn sent_whole(
        rig: &Rig,
        dest: &Path,
        said: &[u8],
        size: usize,
        sent: &'static [u8],
    ) -> Answer {
        let query = query(&[
            ("id", ID),
            ("dest", &text(dest)),
            ("size", &size.to_string()),
            ("sha256", &sha_hex(said)),
            ("mtime", &MTIME.to_string()),
            ("mode", "420"),
            ("conflict", "fail"),
        ]);
        let headers = upload_headers(sent.len());
        let answer = put_file(rig.state(), browser(), headers, query, sent.into()).await;
        Answer::of(answer).await
    }

    fn file_finish(dest: &Path, data: &[u8], conflict: &str) -> Value {
        json!({
            "id": ID, "dest": text(dest), "kind": "file", "size": data.len(),
            "sha256": sha_hex(data), "mtime": MTIME, "mode": 0o755, "conflict": conflict,
        })
    }

    fn dir_finish(id: &str, dest: &Path, conflict: &str) -> Value {
        json!({
            "id": id, "dest": text(dest), "kind": "dir", "mtime": MTIME,
            "mode": 0o700, "conflict": conflict,
        })
    }

    fn link_finish(id: &str, dest: &Path, conflict: &str) -> Value {
        json!({
            "id": id, "dest": text(dest), "kind": "link",
            "target": "/nonexistent/x", "conflict": conflict,
        })
    }

    fn placed_row(rig: &Rig, id: &str) -> Option<(String, String)> {
        let sql = "SELECT path, sha256 FROM transfer_placed WHERE id = ?1";
        let row = |r: &rusqlite::Row| Ok((r.get(0)?, r.get(1)?));
        rig.db().query_row(sql, [id], row).ok()
    }

    fn at(rig: &Rig, path: &Path) -> Value {
        json!({ "path": rig.normalized(path) })
    }

    #[track_caller]
    fn assert_time_and_mode(path: &Path, mtime: i64, mode: u32) {
        assert_eq!(mtime_of(path) / 1000, mtime / 1000);
        if let Some(found) = hub_platform::unix_mode(&fs::metadata(path).unwrap()) {
            assert_eq!(found & 0o7777, mode);
        }
    }

    #[tokio::test]
    async fn a_link_meeting_a_file_is_a_conflict_of_files() {
        let rig = Rig::new();
        let dest = rig.folder("in");
        rig.file("in/l", b"old");
        let items = [Incoming {
            rel: "l".to_string(),
            kind: TransferKind::Link,
        }];
        let checked = json!(check(&rig.state, &dest, &items).await.unwrap());
        let conflict = json!([{"rel": "l", "existing": "file", "incoming": "file"}]);
        assert_eq!(checked["conflicts"], conflict);
    }

    #[tokio::test]
    async fn a_cut_connection_keeps_what_was_written() {
        let rig = Rig::new();
        let dest = rig.at("in/f.bin");
        let part = part_of(ID, &dest);
        let (state, to) = (rig.state(), text(&dest));
        let writing = tokio::spawn(async move {
            let query = query(&[("id", ID), ("dest", &to), ("offset", "0")]);
            let headers = upload_headers(1_000_000);
            put_part(
                state,
                browser(),
                headers,
                query,
                stalled_after(bytes(10_000)),
            )
            .await
        });
        eventually_len(&part, 10_000).await;
        writing.abort();
        assert!(writing.await.unwrap_err().is_cancelled());
        assert_eq!(length_of_part(&rig, &dest).await, json!({"length": 10_000}));
        assert!(fs::read(&part).unwrap() == bytes(10_000));
    }

    #[tokio::test(start_paused = true)]
    async fn a_quiet_connection_keeps_what_was_written() {
        let idle = Duration::from_secs(1);
        let rig = Rig::with_hooks(BaseHooks {
            upload_idle: Some(idle),
            ..BaseHooks::default()
        });
        let dest = rig.at("in/quiet.bin");
        let start = tokio::time::Instant::now();
        let quiet = stalled_after(vec![7u8; 10]);
        put_part_of(&rig, &dest, upload_headers(1000), quiet).await;
        assert_eq!(start.elapsed(), idle);
        assert_eq!(fs::read(part_of(ID, &dest)).unwrap(), [7u8; 10]);
    }

    #[tokio::test]
    async fn a_part_needs_the_upload_headers() {
        let rules = PathRules::new(crate::rules());
        let mut headers = upload_headers(3);
        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:7801"));
        let checked = |headers: &HeaderMap| {
            let checked = check_request(&rules, &Method::PUT, PART_PATH, headers, 7801, &[]);
            checked.map_err(|e| (e.status.as_u16(), e.code))
        };
        assert_eq!(checked(&headers), Ok(()));
        headers.remove(hub_base::guard::UPLOAD_HEADER);
        assert_eq!(checked(&headers), Err((415, "UNSUPPORTED_MEDIA_TYPE")));

        let rig = Rig::new();
        let dest = rig.at("f.bin");
        let mut headers = upload_headers(3);
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain"));
        let r = put_part_of(&rig, &dest, headers, "abc".into()).await;
        r.assert_error(400, "BAD_REQUEST");
        assert!(!part_of(ID, &dest).exists());
    }

    #[tokio::test]
    async fn a_part_is_not_held_to_the_body_limit() {
        let rules = PathRules::new(crate::rules());
        let data = bytes(300 * 1024);
        assert!(rules.limit_of_request(PART_PATH) < data.len());
        let headers = upload_headers(data.len());
        for path in [PART_PATH, FILE_PATH] {
            let is_upload = is_upload_request(&rules, &Method::PUT, path, &headers);
            assert!(is_upload, "{path}");
        }
        let rig = Rig::new();
        let dest = rig.at("f.bin");
        write_whole_part(&rig, &dest, &data).await;
        assert!(fs::read(part_of(ID, &dest)).unwrap() == data);
    }

    #[tokio::test]
    async fn a_part_missing_or_not_its_size_is_a_mismatch() {
        let rig = Rig::new();
        rig.folder("in");
        let dest = rig.at("in/f.bin");
        let data = bytes(1000);
        let asked = file_finish(&dest, &data, "fail");
        let r = finished(&rig, &asked).await;
        r.assert_error(409, "PART_MISMATCH");
        write_whole_part(&rig, &dest, &data[..999]).await;
        let r = finished(&rig, &asked).await;
        r.assert_error(409, "PART_MISMATCH");
        assert!(fs::read(part_of(ID, &dest)).unwrap() == data[..999]);
        assert!(!dest.exists());
    }

    #[tokio::test]
    async fn a_finish_sent_again_answers_the_same() {
        let rig = Rig::new();
        let dest = rig.file("in/x.txt", b"old");
        let dir = rig.at("in");
        write_whole_part(&rig, &dest, b"new").await;
        let asked = file_finish(&dest, b"new", "keep");
        let kept = dir.join("x (1).txt");
        assert_eq!(finished(&rig, &asked).await.json(), at(&rig, &kept));
        assert_eq!(finished(&rig, &asked).await.json(), at(&rig, &kept));
        assert_eq!(names_in(&dir), ["x (1).txt", "x.txt"]);

        fs::write(&kept, b"changed").unwrap();
        assert_eq!(finished(&rig, &asked).await.json(), at(&rig, &kept));
        assert_eq!(fs::read(&kept).unwrap(), b"changed");
        assert_eq!(parts_kept(&rig), 0);
    }

    #[tokio::test]
    async fn home_and_the_folders_above_hubs_are_merged_into() {
        let rig = Rig::new();
        let above = rig.tmp.path().to_path_buf();
        for (number, dest) in [(40, rig.home()), (41, above)] {
            let asked = dir_finish(&numbered(number), &dest, "fail");
            assert_eq!(finished(&rig, &asked).await.json(), at(&rig, &dest));
            assert_time_and_mode(&dest, MTIME, 0o700);
        }
        assert!(rig.data_dir().is_dir());
    }

    #[tokio::test]
    async fn a_folder_is_made_or_merged_with_its_time() {
        let rig = Rig::new();
        let empty = rig.at("in/empty");
        let asked = dir_finish(ID, &empty, "fail");
        assert_eq!(finished(&rig, &asked).await.json(), at(&rig, &empty));
        assert!(empty.is_dir());
        assert_time_and_mode(&empty, MTIME, 0o700);
        assert_eq!(placed_row(&rig, ID), None);

        let full = rig.folder("in/full");
        rig.file("in/full/a.txt", b"a");
        let asked = dir_finish(&numbered(18), &full, "fail");
        assert_eq!(finished(&rig, &asked).await.json(), at(&rig, &full));
        assert_eq!(names_in(&full), ["a.txt"]);
        assert_time_and_mode(&full, MTIME, 0o700);
    }

    #[tokio::test]
    async fn a_folder_meeting_a_file_is_kept_beside_it() {
        let rig = Rig::new();
        let dest = rig.file("in/d", b"file");
        let r = finished(&rig, &dir_finish(ID, &dest, "fail")).await;
        r.assert_error(409, "SKIPPED_NEW_CONFLICT");
        assert!(dest.is_file());

        let kept = rig.at("in/d (1)");
        let asked = dir_finish(ID, &dest, "keep");
        for _ in 0..2 {
            assert_eq!(finished(&rig, &asked).await.json(), at(&rig, &kept));
            assert!(kept.is_dir() && dest.is_file());
            assert_eq!(names_in(&rig.at("in")), ["d", "d (1)"]);
        }

        let mut after = asked;
        after["mtime"] = json!(MTIME + 3_600_000);
        after["mode"] = json!(0o750);
        assert_eq!(finished(&rig, &after).await.json(), at(&rig, &kept));
        assert_time_and_mode(&kept, MTIME + 3_600_000, 0o750);
        assert_eq!(names_in(&rig.at("in")), ["d", "d (1)"]);

        fs::remove_dir(&kept).unwrap();
        fs::write(&kept, b"now a file").unwrap();
        assert_eq!(finished(&rig, &after).await.json(), at(&rig, &kept));
        assert_eq!(fs::read(&kept).unwrap(), b"now a file");
    }

    #[tokio::test]
    async fn a_folder_replaces_the_file_it_meets() {
        let rig = Rig::new();
        let dest = rig.file("in/d", b"file");
        let asked = dir_finish(ID, &dest, "replace");
        assert_eq!(finished(&rig, &asked).await.json(), at(&rig, &dest));
        assert!(dest.is_dir());
        assert_eq!(rig.trashed_items(), 1);
        let sql = "SELECT id, reason FROM trash_items";
        let row = |r: &rusqlite::Row| Ok((r.get(0)?, r.get(1)?));
        let (id, reason): (String, String) = rig.db().query_row(sql, [], row).unwrap();
        assert_eq!(reason, "replaced");
        assert_eq!(fs::read(rig.in_trash(&id)).unwrap(), b"file");
    }

    /// Windows: only with Developer Mode or as an administrator.
    fn can_make_links(dir: &Path) -> bool {
        let probe = dir.join(".probe-link");
        let made = crate::rig::link(Path::new("x"), &probe);
        let _ = fs::remove_file(&probe);
        made
    }

    #[tokio::test]
    async fn a_link_is_made_holding_its_target() {
        let rig = Rig::new();
        let dir = rig.folder("in");
        let dest = dir.join("l");
        let r = finished(&rig, &link_finish(ID, &dest, "fail")).await;
        if !can_make_links(&dir) {
            let message = r.assert_error(409, "LINK_UNSUPPORTED");
            assert_eq!(message, "link not copied (points to /nonexistent/x)");
            assert!(names_in(&dir).is_empty());
            return;
        }
        assert_eq!(r.json(), at(&rig, &dest));
        let target = text(&fs::read_link(&dest).unwrap()).replace('\\', "/");
        assert_eq!(target, "/nonexistent/x");
        let placed = (rig.normalized(&dest), String::new());
        assert_eq!(placed_row(&rig, ID), Some(placed));

        let asked = link_finish(&numbered(18), &dest, "keep");
        let kept = dir.join("l (1)");
        assert_eq!(finished(&rig, &asked).await.json(), at(&rig, &kept));
        assert_eq!(names_in(&dir), ["l", "l (1)"]);
    }

    #[tokio::test]
    async fn a_small_file_is_put_at_its_name_in_one_request() {
        let rig = Rig::new();
        let dest = rig.at("in/s.txt");
        let hello = b"hello world";
        let r = sent_whole(&rig, &dest, hello, hello.len(), hello).await;
        assert_eq!(r.json(), at(&rig, &dest));
        assert_eq!(fs::read(&dest).unwrap(), hello);
        assert_time_and_mode(&dest, MTIME, 0o644);
        let placed = (rig.normalized(&dest), sha_hex(hello));
        assert_eq!(placed_row(&rig, ID), Some(placed));

        let r = sent_whole(&rig, &dest, b"other text", 10, b"other text").await;
        assert_eq!(r.json(), at(&rig, &dest));
        assert_eq!(fs::read(&dest).unwrap(), hello);
        assert_eq!(names_in(&rig.at("in")), ["s.txt"]);
        assert_eq!(parts_kept(&rig), 0);
    }

    #[tokio::test]
    async fn a_small_file_that_is_not_what_was_sent_leaves_nothing() {
        let rig = Rig::new();
        let dir = rig.folder("in");
        let dest = dir.join("s.txt");
        for (said, sent) in [
            (&b"hello world"[..], &b"hello wurld"[..]),
            (b"hello world!", b"hello world"),
            (b"hi", b"hi there"),
        ] {
            let r = sent_whole(&rig, &dest, said, said.len(), sent).await;
            r.assert_error(409, "HASH_MISMATCH");
        }
        assert!(names_in(&dir).is_empty());
        assert_eq!(placed_row(&rig, ID), None);
    }

    #[tokio::test]
    async fn a_small_file_over_8_mib_is_refused() {
        let rig = Rig::new();
        let dest = rig.at("in/s.bin");
        let r = sent_whole(&rig, &dest, b"", 8 * 1024 * 1024 + 1, b"abc").await;
        r.assert_error(400, "BAD_REQUEST");
        assert!(!rig.at("in").exists());
    }

    async fn discarded(rig: &Rig, parts: Value) {
        let asked = body(&json!({ "parts": parts }));
        let answer = post_discard(rig.state(), browser(), HeaderMap::new(), asked).await;
        assert_eq!(Answer::of(answer).await.json(), json!({}));
    }

    #[tokio::test]
    async fn discarding_drops_the_parts_and_what_was_noted() {
        let rig = Rig::new();
        let (kept, small) = (rig.at("in/a.bin"), rig.at("in/s.txt"));
        let r = sent_whole(&rig, &small, b"s", 1, b"s").await;
        assert_eq!(r.json(), at(&rig, &small));
        let placed_id = numbered(20);
        let sql = "UPDATE transfer_placed SET id = ?1";
        assert_eq!(rig.db().execute(sql, [&placed_id]), Ok(1));
        write_whole_part(&rig, &kept, b"abc").await;

        let parts = json!([
            {"id": ID, "dest": text(&kept)},
            {"id": numbered(19), "dest": text(&rig.at("in/b.bin"))},
            {"id": placed_id, "dest": text(&small)},
        ]);
        discarded(&rig, parts).await;
        assert!(!part_of(ID, &kept).exists());
        assert_eq!(placed_row(&rig, &placed_id), None);
        assert_eq!(fs::read(&small).unwrap(), b"s");
    }

    #[tokio::test]
    async fn discarding_stops_a_writer() {
        let rig = Rig::new();
        let dest = rig.at("in/f.bin");
        let part = part_of(ID, &dest);
        let (state, to) = (rig.state(), text(&dest));
        let writing = tokio::spawn(async move {
            let query = query(&[("id", ID), ("dest", &to), ("offset", "0")]);
            let headers = upload_headers(1_000_000);
            put_part(state, browser(), headers, query, stalled_after(bytes(5000))).await
        });
        let written = || fs::metadata(&part).is_ok_and(|m| m.len() == 5000);
        eventually("the writer wrote", written).await;
        let limit = Duration::from_secs(5);
        let parts = json!([{"id": ID, "dest": text(&dest)}]);
        let discarding = tokio::time::timeout(limit, discarded(&rig, parts)).await;
        assert!(discarding.is_ok());
        assert!(!part.exists());
        assert!(tokio::time::timeout(limit, writing).await.is_ok());
    }
}
