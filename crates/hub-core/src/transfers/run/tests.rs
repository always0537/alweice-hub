use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Bytes;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use futures_util::StreamExt;

use super::local::api_error;
use super::remote::{Counted, RemoteSide, answer_error, discard_batches, plan_line};
use super::side::{ByteStream, Side, SideError, written};
use crate::error::ApiError;
use crate::files::manage::errors::{ItemCode, ItemError};
use crate::files::transfer::TransferKind;
use crate::files::transfer::source::{PlanItem, PlanLine, Top, open_read};
use crate::files::transfer::target::{FileId, Part};
use crate::machines::datalink::{LinkError, TransferClient, TransferError};

const FILE: &str = "01JF0000000000000000000000-3";

fn file_id() -> FileId {
    FileId::parse(FILE).unwrap()
}

/// How the remote side reads `e` once a route answered it.
async fn as_remote(e: &ApiError) -> SideError {
    let resp = e.clone().into_response();
    let status = resp.status().as_u16();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    answer_error(status, &body)
}

fn item(code: &str, message: &str) -> SideError {
    SideError::item(code, message)
}

// ---- V2: the same error from either side ----

#[tokio::test]
async fn both_sides_read_an_item_error_the_same() {
    let errors = [
        ItemError::gone().into_api(),
        ItemError::new(ItemCode::InUse, "in use by another program").into_api(),
        ItemError::changed().into_api(),
        ApiError::new(
            StatusCode::CONFLICT,
            "HASH_MISMATCH",
            "What arrived differs.",
        ),
        ApiError::new(
            StatusCode::CONFLICT,
            "PART_MISMATCH",
            "The part is missing.",
        ),
        ApiError::new(StatusCode::CONFLICT, "NOT_EMPTY", "Something new is in it."),
        ItemError::link_unsupported("/x").into_api(),
        ItemError::skipped_new_conflict().into_api(),
        ItemError::new(ItemCode::DiskFull, "disk is full").into_api(),
        ItemError::new(ItemCode::Failed, "it broke").into_api(),
    ];
    for e in &errors {
        let local = api_error(e);
        assert_eq!(local, item(e.code, &e.message), "{}", e.code);
        assert_eq!(as_remote(e).await, local, "{}", e.code);
    }
}

#[tokio::test]
async fn an_offset_mismatch_carries_the_part_length() {
    let body = serde_json::json!({
        "error": {"code": "OFFSET_MISMATCH", "message": "The part is 5 bytes long."},
        "length": 5,
    });
    assert_eq!(
        answer_error(409, body.to_string().as_bytes()),
        SideError::Item {
            code: "OFFSET_MISMATCH".into(),
            message: "The part is 5 bytes long.".into(),
            length: Some(5),
        }
    );
    // Beside any other error a length means nothing.
    let other = serde_json::json!({"error": {"code": "FAILED", "message": "x"}, "length": 5});
    assert_eq!(
        answer_error(500, other.to_string().as_bytes()),
        item("FAILED", "x")
    );
}

#[test]
fn an_answer_without_an_error_body_fails_with_its_status() {
    assert_eq!(
        answer_error(502, b"<html>Bad gateway</html>"),
        item("FAILED", "502")
    );
    assert_eq!(answer_error(500, br#"{"oops": 1}"#), item("FAILED", "500"));
}

#[test]
fn a_machine_that_cannot_be_reached_is_a_machine_error() {
    let offline = SideError::Machine(LinkError::MachineOffline);
    assert_eq!(
        SideError::from(TransferError::Unreachable("refused".into())),
        offline
    );
    assert_eq!(SideError::from(TransferError::Offline), offline);
    for e in [
        LinkError::MachineOffline,
        LinkError::Updating,
        LinkError::Incompatible {
            need: "1.2.3".into(),
            older: "m1".into(),
        },
        LinkError::Tunnel("no".into()),
    ] {
        assert_eq!(SideError::from(e.clone()), SideError::Machine(e));
    }
    assert!(matches!(
        SideError::from(TransferError::Retry),
        SideError::Interrupted(_)
    ));
}

fn chunks(
    parts: Vec<io::Result<Bytes>>,
) -> impl futures_util::Stream<Item = io::Result<Bytes>> + Unpin {
    futures_util::stream::iter(parts)
}

#[tokio::test]
async fn a_body_shorter_than_its_length_ends_in_an_error() {
    let short = Counted::new(chunks(vec![Ok(Bytes::from_static(b"abc"))]), 5);
    let got: Vec<io::Result<Bytes>> = short.collect().await;
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].as_ref().unwrap(), &Bytes::from_static(b"abc"));
    assert_eq!(
        got[1].as_ref().unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );

    let whole = Counted::new(chunks(vec![Ok(Bytes::from_static(b"abcde"))]), 5);
    let got: Vec<io::Result<Bytes>> = whole.collect().await;
    assert_eq!(got.len(), 1);
    assert!(got[0].is_ok());

    let broken = Counted::new(
        chunks(vec![
            Ok(Bytes::from_static(b"ab")),
            Err(io::Error::other("reset")),
            Ok(Bytes::from_static(b"cde")),
        ]),
        5,
    );
    let got: Vec<io::Result<Bytes>> = broken.collect().await;
    assert_eq!(got.len(), 2, "nothing after the error");
    assert!(got[1].is_err());
}

#[test]
fn a_write_counts_only_once_the_part_is_as_long_as_sent() {
    assert_eq!(written(false, 10, 5, 15), Ok(()));
    assert!(matches!(
        written(false, 10, 5, 14),
        Err(SideError::Interrupted(_))
    ));
    assert!(matches!(
        written(true, 10, 5, 15),
        Err(SideError::Interrupted(_))
    ));
}

// ---- I1 and I7 as the remote side sends and reads them ----

#[test]
fn a_plan_line_reads_back_as_it_was_sent() {
    let lines = vec![
        PlanLine::Tops(vec![
            Top {
                path: "/home/wc/data".into(),
                name: "data".into(),
                kind: Some(TransferKind::Dir),
                trash: Some(true),
                error: None,
            },
            Top {
                path: "/home/wc/gone".into(),
                name: "gone".into(),
                kind: None,
                trash: None,
                error: Some(ItemError::gone()),
            },
        ]),
        PlanLine::Item(PlanItem {
            top: 0,
            rel: String::new(),
            kind: Some(TransferKind::Dir),
            size: None,
            mtime: Some(1_700_000_000_000),
            mode: Some(Some(0o755)),
            target: None,
            error: None,
        }),
        PlanLine::Item(PlanItem {
            top: 0,
            rel: "a.txt".into(),
            kind: Some(TransferKind::File),
            size: Some(3),
            mtime: Some(5),
            mode: Some(None),
            target: None,
            error: None,
        }),
        PlanLine::Item(PlanItem {
            top: 0,
            rel: "l".into(),
            kind: Some(TransferKind::Link),
            size: None,
            mtime: None,
            mode: None,
            target: Some("/nonexistent/x".into()),
            error: None,
        }),
        PlanLine::Item(PlanItem {
            top: 0,
            rel: "fifo".into(),
            kind: None,
            size: None,
            mtime: None,
            mode: None,
            target: None,
            error: Some(ItemError::new(ItemCode::Failed, "not a regular file")),
        }),
        PlanLine::End { files: 2, bytes: 3 },
    ];
    for line in lines {
        let sent = serde_json::to_value(&line).unwrap();
        assert_eq!(plan_line(&sent), Some(line), "{sent}");
    }
}

#[test]
fn a_discard_goes_in_batches_the_target_takes() {
    let parts: Vec<Part> = (0..2500)
        .map(|n| Part {
            id: FileId::parse(&format!("01JF0000000000000000000000-{n}")).unwrap(),
            dest: PathBuf::from(format!("/in/{n}")),
        })
        .collect();
    let batches = discard_batches(&parts);
    let sizes: Vec<usize> = batches
        .iter()
        .map(|b| b["parts"].as_array().unwrap().len())
        .collect();
    assert_eq!(sizes.iter().sum::<usize>(), 2500);
    assert!(sizes.iter().all(|n| *n <= 1000), "{sizes:?}");

    let long = "x".repeat(1000);
    let parts: Vec<Part> = (0..200)
        .map(|n| Part {
            id: FileId::parse(&format!("01JF0000000000000000000000-{n}")).unwrap(),
            dest: PathBuf::from(format!("/in/{long}/{n}")),
        })
        .collect();
    let batches = discard_batches(&parts);
    assert!(batches.len() > 1);
    let total: usize = batches
        .iter()
        .map(|b| b["parts"].as_array().unwrap().len())
        .sum();
    assert_eq!(total, 200);
    assert!(batches.iter().all(|b| b.to_string().len() <= 48 * 1024));
}

// ---- V21: the remote side's write ----

/// A route for `PUT /api/files/transfer/part` that reads the whole body and answers `answer`
/// with the bytes it got; the base URL it listens on.
async fn part_route(
    answer: impl Fn(u64) -> axum::response::Response + Clone + Send + Sync + 'static,
) -> String {
    use axum::routing::put;
    let app = axum::Router::new().route(
        crate::files::transfer::PART_PATH,
        put(move |body: axum::body::Body| {
            let answer = answer.clone();
            async move {
                let mut got = 0u64;
                let mut data = body.into_data_stream();
                while let Some(chunk) = data.next().await {
                    match chunk {
                        Ok(c) => got += c.len() as u64,
                        Err(_) => break,
                    }
                }
                answer(got)
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    base
}

fn length(n: u64) -> axum::response::Response {
    axum::Json(serde_json::json!({ "length": n })).into_response()
}

fn body_of(parts: Vec<io::Result<Bytes>>) -> ByteStream {
    Box::pin(futures_util::stream::iter(parts))
}

#[tokio::test]
async fn a_remote_write_whose_source_breaks_off_is_interrupted() {
    let base = part_route(length).await;
    let side = RemoteSide::new(TransferClient::for_test(&base));
    let body = body_of(vec![
        Ok(Bytes::from(vec![1u8; 1000])),
        Err(io::Error::other("the original changed")),
    ]);
    let got = side
        .write(&file_id(), &PathBuf::from("/in/a"), 0, 4000, body)
        .await;
    assert!(matches!(got, Err(SideError::Interrupted(_))), "{got:?}");
}

#[tokio::test]
async fn a_remote_write_of_a_file_that_changes_meanwhile_is_interrupted() {
    let base = part_route(length).await;
    let side = RemoteSide::new(TransferClient::for_test(&base));
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("f");
    write_real(&f, &[1; 200_000], MTIME);
    let reading = open_read(&f, 0).await.unwrap();
    write_real(&f, &[2; 200_000], MTIME + 5);
    let got = side
        .write(
            &file_id(),
            &PathBuf::from("/in/a"),
            0,
            200_000,
            reading.body,
        )
        .await;
    assert!(matches!(got, Err(SideError::Interrupted(_))), "{got:?}");
}

#[tokio::test]
async fn a_remote_write_that_ends_short_is_interrupted() {
    // The target answers the length it got, less than was to come.
    let base = part_route(|got| length(got / 2)).await;
    let side = RemoteSide::new(TransferClient::for_test(&base));
    let body = body_of(vec![Ok(Bytes::from(vec![1u8; 1000]))]);
    let got = side
        .write(&file_id(), &PathBuf::from("/in/a"), 0, 1000, body)
        .await;
    assert!(matches!(got, Err(SideError::Interrupted(_))), "{got:?}");

    let base = part_route(length).await;
    let side = RemoteSide::new(TransferClient::for_test(&base));
    let body = body_of(vec![Ok(Bytes::from(vec![1u8; 1000]))]);
    assert_eq!(
        side.write(&file_id(), &PathBuf::from("/in/a"), 0, 1000, body)
            .await,
        Ok(())
    );
}

#[tokio::test]
async fn a_remote_offset_mismatch_answers_the_length() {
    let base = part_route(|_| {
        let body = serde_json::json!({
            "error": {"code": "OFFSET_MISMATCH", "message": "The part is 7 bytes long."},
            "length": 7,
        });
        (StatusCode::CONFLICT, axum::Json(body)).into_response()
    })
    .await;
    let side: Arc<dyn Side> = Arc::new(RemoteSide::new(TransferClient::for_test(&base)));
    let body = body_of(vec![Ok(Bytes::from_static(b"abc"))]);
    let got = side
        .write(&file_id(), &PathBuf::from("/in/a"), 3, 3, body)
        .await;
    assert_eq!(
        got,
        Err(SideError::Item {
            code: "OFFSET_MISMATCH".into(),
            message: "The part is 7 bytes long.".into(),
            length: Some(7),
        })
    );
}

// ---- the engine, with a fake pair of machines ----

use std::sync::Mutex;
use std::time::Duration;

use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use super::speed::{Speed, eta};
use super::{EndState, RunEvent, RunHandle, Runner};
use crate::clock::ManualClock;
use crate::server::Db;
use crate::transfers::fake::{Act, Changes, Fake, FakeSides, X, Y, write_real};

const T: &str = "01JF0000000000000000000000";
const MIB: u64 = 1024 * 1024;
const MTIME: i64 = 1000;
const NOW: i64 = 1_800_000_000;

/// One item of a test plan under the top `/x/src`, which goes to `/y/in/src`.
#[derive(Clone)]
struct Spec {
    rel: String,
    kind: Option<&'static str>,
    size: u64,
    target: Option<String>,
    answer: &'static str,
    state: &'static str,
    trash: Option<bool>,
}

fn spec(rel: &str, kind: Option<&'static str>, size: u64) -> Spec {
    Spec {
        rel: rel.to_string(),
        kind,
        size,
        target: None,
        answer: "fail",
        state: "todo",
        trash: None,
    }
}

fn dir(rel: &str) -> Spec {
    spec(rel, Some("dir"), 0)
}

fn file(rel: &str, size: u64) -> Spec {
    spec(rel, Some("file"), size)
}

fn link(rel: &str, target: &str) -> Spec {
    Spec {
        target: Some(target.to_string()),
        ..spec(rel, Some("link"), 0)
    }
}

impl Spec {
    fn state(mut self, state: &'static str) -> Spec {
        self.state = state;
        self
    }

    fn answer(mut self, answer: &'static str) -> Spec {
        self.answer = answer;
        self
    }

    fn trash(mut self, trash: Option<bool>) -> Spec {
        self.trash = trash;
        self
    }
}

fn content(seq: usize, size: u64) -> Vec<u8> {
    (0..size)
        .map(|n| (n as u8).wrapping_mul(31).wrapping_add(seq as u8))
        .collect()
}

fn src(rel: &str) -> String {
    if rel.is_empty() {
        "/x/src".to_string()
    } else {
        format!("/x/src/{rel}")
    }
}

struct Setup {
    _dir: tempfile::TempDir,
    db: Db,
    fake: Arc<Fake>,
}

async fn setup(op: &str, no_trash: Option<&str>, items: Vec<Spec>) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::new(crate::store::open(dir.path()).unwrap());
    let fake = Fake::new();
    let files = items.iter().filter(|s| s.kind != Some("dir")).count() as i64;
    let bytes: u64 = items
        .iter()
        .filter(|s| s.kind == Some("file"))
        .map(|s| s.size)
        .sum();
    for (seq, s) in items.iter().enumerate() {
        if s.kind == Some("file") {
            fake.add_x(&src(&s.rel), content(seq, s.size), MTIME);
        }
    }
    let (op, no_trash) = (op.to_string(), no_trash.map(str::to_string));
    db.call(move |c| {
        c.execute(
            "INSERT INTO transfers (id, op, from_machine, to_machine, dest, name, count, state,
                                    files, done_files, bytes, done_bytes, failed, no_trash, seq, at)
             VALUES (?1, ?2, ?3, ?4, '/y/in', 'src', 1, 'queued', ?5, 0, ?6, 0, 0, ?7, 0, 1)",
            rusqlite::params![T, op, X, Y, files, bytes as i64, no_trash],
        )?;
        for (seq, s) in items.iter().enumerate() {
            let dest_rel = if s.rel.is_empty() {
                "src".to_string()
            } else {
                format!("src/{}", s.rel)
            };
            let trash = if s.rel.is_empty() {
                Some(s.trash.unwrap_or(true))
            } else {
                None
            };
            c.execute(
                "INSERT INTO transfer_items (transfer, seq, top, rel, kind, size, mtime, mode,
                                             target, dest_rel, answer, state, trash)
                 VALUES (?1, ?2, '/x/src', ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9, ?10, ?11)",
                rusqlite::params![
                    T,
                    seq as i64,
                    s.rel,
                    s.kind,
                    (s.kind == Some("file")).then_some(s.size as i64),
                    MTIME,
                    s.target,
                    dest_rel,
                    s.answer,
                    s.state,
                    trash,
                ],
            )?;
        }
        Ok(())
    })
    .await
    .unwrap();
    Setup {
        _dir: dir,
        db,
        fake,
    }
}

fn runner(s: &Setup) -> Runner {
    Runner::new(
        s.db.clone(),
        Arc::new(FakeSides(s.fake.clone())),
        Arc::new(ManualClock::new(NOW)),
    )
}

fn start(s: &Setup) -> RunHandle {
    runner(s).start(T.to_string(), CancellationToken::new())
}

/// The events until `Ended`, resuming at once after each `Resumed`.
async fn to_end(mut h: RunHandle) -> (EndState, Vec<RunEvent>) {
    let mut seen = Vec::new();
    while let Some(e) = h.events.recv().await {
        seen.push(e);
        match e {
            RunEvent::Resumed => h.resume(),
            RunEvent::Ended(end) => return (end, seen),
            _ => {}
        }
    }
    panic!("the run ended without Ended: {seen:?}");
}

async fn run(s: &Setup) -> EndState {
    let (end, _) = to_end(start(s)).await;
    s.fake.assert_no_overlap();
    end
}

#[derive(Debug, PartialEq)]
struct Row {
    state: String,
    wait: Option<String>,
    done_files: i64,
    done_bytes: i64,
    failed: i64,
    ended: Option<i64>,
}

async fn transfer(db: &Db) -> Row {
    db.call(|c| {
        c.query_row(
            "SELECT state, wait, done_files, done_bytes, failed, ended FROM transfers",
            [],
            |r| {
                Ok(Row {
                    state: r.get(0)?,
                    wait: r.get(1)?,
                    done_files: r.get(2)?,
                    done_bytes: r.get(3)?,
                    failed: r.get(4)?,
                    ended: r.get(5)?,
                })
            },
        )
    })
    .await
    .unwrap()
}

/// Each item's state, and its error's code when it has one.
async fn items(db: &Db) -> Vec<(String, Option<String>)> {
    db.call(|c| {
        let mut stmt = c.prepare("SELECT state, error FROM transfer_items ORDER BY seq")?;
        stmt.query_map([], |r| {
            let error: Option<String> = r.get(1)?;
            let code = error.map(|e| {
                let v: serde_json::Value = serde_json::from_str(&e).unwrap();
                v["code"].as_str().unwrap().to_string()
            });
            Ok((r.get(0)?, code))
        })?
        .collect()
    })
    .await
    .unwrap()
}

fn states(rows: &[(String, Option<String>)]) -> Vec<&str> {
    rows.iter().map(|(s, _)| s.as_str()).collect()
}

fn hold(n: usize, hook_line: &'static str) -> impl FnMut(&str) -> Option<Act> + Send {
    let mut left = n;
    move |call: &str| {
        (call == hook_line && left > 0).then(|| {
            left -= 1;
            Act::Fail(SideError::item("HASH_MISMATCH", "wrong"))
        })
    }
}

fn fail_with(code: &'static str) -> Act {
    Act::Fail(SideError::item(code, code.to_lowercase()))
}

// ---- V3 ----

#[tokio::test(start_paused = true)]
async fn a_folder_is_copied_file_by_file() {
    let s = setup(
        "copy",
        None,
        vec![
            dir(""),
            dir("empty"),
            file("small.bin", 3 * MIB),
            file("big.bin", 20 * MIB),
            link("link", "/nonexistent/x"),
        ],
    )
    .await;
    let (end, events) = to_end(start(&s)).await;
    assert_eq!(end, EndState::Done);
    assert_eq!(events.last(), Some(&RunEvent::Ended(EndState::Done)));
    assert_eq!(
        s.fake.calls(),
        vec![
            "finish 1 dir",
            "read /x/src/small.bin@0",
            "put_small 2",
            "put_small 2 end",
            "read /x/src/big.bin@0",
            "write 3@0",
            "finish 3 file",
            "finish 4 link",
            "finish 0 dir",
        ]
    );
    let row = transfer(&s.db).await;
    assert_eq!(row.state, "done");
    assert_eq!(row.done_files, 3);
    assert_eq!(row.done_bytes, (23 * MIB) as i64);
    assert_eq!(row.failed, 0);
    assert_eq!(row.ended, Some(NOW * 1000));
    assert!(row.wait.is_none());
    assert_eq!(states(&items(&s.db).await), vec!["done"; 5]);
    let y = s.fake.y.lock().unwrap();
    assert_eq!(y["/y/in/src/big.bin"], content(3, 20 * MIB));
    assert_eq!(y["/y/in/src/small.bin"], content(2, 3 * MIB));
    s.fake.assert_no_overlap();
}

#[tokio::test(start_paused = true)]
async fn a_transfer_of_empty_folders_is_done() {
    let s = setup("copy", None, vec![dir(""), dir("a"), dir("a/b")]).await;
    assert_eq!(run(&s).await, EndState::Done);
    assert_eq!(
        s.fake.calls(),
        vec!["finish 2 dir", "finish 1 dir", "finish 0 dir"]
    );
}

// ---- V4 ----

#[tokio::test(start_paused = true)]
async fn small_files_go_four_at_a_time_and_are_written_in_order() {
    let mut plan = vec![dir("")];
    for n in 1..=10 {
        plan.push(file(&format!("s{n}"), 10));
    }
    let s = setup("copy", None, plan).await;
    let gates: Vec<Arc<Semaphore>> = (0..=10).map(|_| Arc::new(Semaphore::new(0))).collect();
    let held = gates.clone();
    s.fake.hook(move |call| {
        let seq: usize = call.strip_prefix("put_small ")?.parse().ok()?;
        Some(Act::Hold(held[seq].clone()))
    });
    let h = start(&s);
    // The first four wait; a later one is let go first.
    while s.fake.small_max.load(std::sync::atomic::Ordering::SeqCst) < 4 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    gates[4].add_permits(1);
    tokio::time::sleep(Duration::from_secs(3)).await;
    let now = items(&s.db).await;
    assert_eq!(now[4].0, "todo", "written before the ones ahead of it");
    for g in &gates {
        g.add_permits(1);
    }
    let (end, _) = to_end(h).await;
    assert_eq!(end, EndState::Done);
    assert_eq!(
        s.fake.small_max.load(std::sync::atomic::Ordering::SeqCst),
        4
    );
    assert_eq!(states(&items(&s.db).await), vec!["done"; 11]);
    s.fake.assert_no_overlap();
}

#[tokio::test(start_paused = true)]
async fn a_large_file_waits_for_the_small_ones_around_it() {
    let mut plan = vec![dir("")];
    for n in 1..=5 {
        plan.push(file(&format!("s{n}"), 10));
    }
    plan.push(file("big", 9 * MIB));
    for n in 7..=9 {
        plan.push(file(&format!("s{n}"), 10));
    }
    let s = setup("copy", None, plan).await;
    assert_eq!(run(&s).await, EndState::Done);
    let calls = s.fake.calls();
    let at = |line: &str| calls.iter().position(|c| c == line).unwrap();
    for n in 1..=5 {
        assert!(
            at(&format!("put_small {n} end")) < at("read /x/src/big@0"),
            "{calls:?}"
        );
    }
    for n in 7..=9 {
        assert!(
            at("finish 6 file") < at(&format!("read /x/src/s{n}@0")),
            "{calls:?}"
        );
    }
}

// ---- V5 ----

#[tokio::test(start_paused = true)]
async fn a_large_file_whose_hash_is_wrong_is_sent_again_once() {
    let s = setup("copy", None, vec![dir(""), file("big", 9 * MIB)]).await;
    s.fake.hook(hold(1, "finish 1 file"));
    assert_eq!(run(&s).await, EndState::Done);
    assert_eq!(
        s.fake.calls(),
        vec![
            "read /x/src/big@0",
            "write 1@0",
            "finish 1 file",
            "discard 1",
            "read /x/src/big@0",
            "write 1@0",
            "finish 1 file",
            "finish 0 dir",
        ]
    );

    let s = setup(
        "copy",
        None,
        vec![dir(""), file("big", 9 * MIB), file("ok", 9 * MIB)],
    )
    .await;
    s.fake.hook(hold(2, "finish 1 file"));
    assert_eq!(run(&s).await, EndState::Partial);
    let calls = s.fake.calls();
    assert_eq!(calls.iter().filter(|c| *c == "finish 1 file").count(), 2);
    assert_eq!(calls.iter().filter(|c| *c == "discard 1").count(), 2);
    assert_eq!(
        items(&s.db).await,
        vec![
            ("done".into(), None),
            ("failed".into(), Some("HASH_MISMATCH".into())),
            ("done".into(), None),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_small_file_whose_hash_is_wrong_is_sent_again_once() {
    let s = setup("copy", None, vec![dir(""), file("a", 10)]).await;
    s.fake.hook(hold(1, "put_small 1"));
    assert_eq!(run(&s).await, EndState::Done);
    assert_eq!(
        s.fake.calls(),
        vec![
            "read /x/src/a@0",
            "put_small 1",
            "read /x/src/a@0",
            "put_small 1",
            "put_small 1 end",
            "finish 0 dir",
        ]
    );

    let s = setup("copy", None, vec![dir(""), file("a", 10)]).await;
    s.fake.hook(hold(2, "put_small 1"));
    assert_eq!(run(&s).await, EndState::Partial);
    assert_eq!(
        items(&s.db).await[1],
        ("failed".into(), Some("HASH_MISMATCH".into()))
    );
    assert_eq!(transfer(&s.db).await.failed, 1);
}

// ---- V6 ----

#[tokio::test(start_paused = true)]
async fn a_large_file_that_changed_is_sent_again_with_its_new_plan() {
    let s = setup("copy", None, vec![dir(""), file("big", 9 * MIB)]).await;
    // X's file is newer than the plan.
    s.fake.add_x("/x/src/big", content(1, 9 * MIB), MTIME + 5);
    assert_eq!(run(&s).await, EndState::Done);
    assert_eq!(
        s.fake.calls(),
        vec![
            "read /x/src/big@0",
            "discard 1",
            "read /x/src/big@0",
            "write 1@0",
            "finish 1 file",
            "finish 0 dir",
        ]
    );
    let mtime: i64 =
        s.db.call(|c| {
            c.query_row("SELECT mtime FROM transfer_items WHERE seq = 1", [], |r| {
                r.get(0)
            })
        })
        .await
        .unwrap();
    assert_eq!(mtime, MTIME + 5);
}

#[tokio::test(start_paused = true)]
async fn a_file_that_changes_twice_fails_as_changed() {
    let s = setup(
        "copy",
        None,
        vec![dir(""), file("big", 9 * MIB), file("ok", 10)],
    )
    .await;
    let mut n = 0;
    s.fake.hook(move |call| {
        (call == "read /x/src/big@0").then(|| {
            n += 1;
            Act::Headers(9 * MIB, MTIME + n)
        })
    });
    assert_eq!(run(&s).await, EndState::Partial);
    let calls = s.fake.calls();
    assert_eq!(
        calls[..4],
        [
            "read /x/src/big@0",
            "discard 1",
            "read /x/src/big@0",
            "discard 1",
        ]
    );
    let rows = items(&s.db).await;
    assert_eq!(rows[1], ("failed".into(), Some("CHANGED".into())));
    let message: String =
        s.db.call(|c| {
            c.query_row("SELECT error FROM transfer_items WHERE seq = 1", [], |r| {
                r.get(0)
            })
        })
        .await
        .unwrap();
    assert!(message.contains("changed while copying"), "{message}");
    assert_eq!(rows[2].0, "done");
}

/// `rel` is a real file at X, written over while it is read, `changes` times over the reads.
/// Each change makes it the next version (`content` of the next seq), a millisecond later.
fn changes_while_read(s: &Setup, seq: usize, rel: &str, size: u64, changes: usize) {
    let path = s._dir.path().join(rel);
    write_real(&path, &content(seq, size), MTIME);
    let read = format!("read {}@", src(rel));
    let changes: Changes = Arc::new(Mutex::new(
        (1..=changes)
            .map(|n| (content(seq + n, size), MTIME + n as i64))
            .collect(),
    ));
    s.fake.hook(move |call| {
        call.starts_with(&read).then(|| Act::Real {
            path: path.clone(),
            changes: changes.clone(),
        })
    });
}

#[tokio::test(start_paused = true)]
async fn a_file_that_changes_while_it_is_read_is_sent_again_as_it_is_then() {
    for size in [9 * MIB, 100_000] {
        let s = setup("copy", None, vec![dir(""), file("f", size)]).await;
        changes_while_read(&s, 1, "f", size, 1);
        assert_eq!(run(&s).await, EndState::Done, "{size}");
        assert!(
            s.fake.y.lock().unwrap()["/y/in/src/f"] == content(2, size),
            "{size}: not the new version"
        );
        assert_eq!(transfer(&s.db).await.failed, 0);
    }
}

#[tokio::test(start_paused = true)]
async fn a_file_that_changes_again_while_it_is_sent_again_fails_and_the_rest_goes_on() {
    for size in [9 * MIB, 100_000] {
        let s = setup("copy", None, vec![dir(""), file("f", size), file("ok", 10)]).await;
        changes_while_read(&s, 1, "f", size, 2);
        assert_eq!(run(&s).await, EndState::Partial, "{size}");
        let rows = items(&s.db).await;
        assert_eq!(rows[1], ("failed".into(), Some("CHANGED".into())));
        assert_eq!(rows[2].0, "done");
        let y = s.fake.y.lock().unwrap();
        assert!(!y.contains_key("/y/in/src/f"), "{size}");
        assert_eq!(y["/y/in/src/ok"], content(2, 10));
    }
}

#[tokio::test(start_paused = true)]
async fn a_resumed_file_whose_hash_says_changed_starts_over() {
    let s = setup(
        "copy",
        None,
        vec![dir(""), file("big", 9 * MIB).state("started")],
    )
    .await;
    s.fake
        .parts
        .lock()
        .unwrap()
        .insert("1".into(), content(1, 9 * MIB)[..MIB as usize].to_vec());
    let mut once = true;
    s.fake.hook(move |call| {
        (call == "hash /x/src/big" && std::mem::take(&mut once)).then(|| fail_with("CHANGED"))
    });
    assert_eq!(run(&s).await, EndState::Done);
    assert_eq!(
        s.fake.calls(),
        vec![
            "part_length 1",
            &format!("read /x/src/big@{MIB}"),
            &format!("write 1@{MIB}"),
            "hash /x/src/big",
            "discard 1",
            "read /x/src/big@0",
            "write 1@0",
            "finish 1 file",
            "finish 0 dir",
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_small_file_that_changed_is_read_again_once() {
    let s = setup("copy", None, vec![dir(""), file("a", 10)]).await;
    s.fake.add_x("/x/src/a", content(1, 12), MTIME + 1);
    assert_eq!(run(&s).await, EndState::Done);
    assert_eq!(
        s.fake.calls(),
        vec![
            "read /x/src/a@0",
            "read /x/src/a@0",
            "put_small 1",
            "put_small 1 end",
            "finish 0 dir",
        ]
    );
    assert_eq!(s.fake.y.lock().unwrap()["/y/in/src/a"], content(1, 12));

    let s = setup("copy", None, vec![dir(""), file("a", 10)]).await;
    let mut n = 0;
    s.fake.hook(move |call| {
        (call == "read /x/src/a@0").then(|| {
            n += 1;
            Act::Headers(10, MTIME + n)
        })
    });
    assert_eq!(run(&s).await, EndState::Partial);
    assert_eq!(
        items(&s.db).await[1],
        ("failed".into(), Some("CHANGED".into()))
    );
}

// ---- V21: a read past the end means the original got shorter ----

#[tokio::test(start_paused = true)]
async fn a_read_past_the_end_starts_the_file_over_once() {
    let s = setup(
        "copy",
        None,
        vec![dir(""), file("big", 9 * MIB).state("started")],
    )
    .await;
    let mut left = 1;
    s.fake.hook(move |call| {
        (call.starts_with("read /x/src/big@") && call != "read /x/src/big@0" && left > 0).then(
            || {
                left -= 1;
                fail_with("RANGE_NOT_SATISFIABLE")
            },
        )
    });
    s.fake
        .parts
        .lock()
        .unwrap()
        .insert("1".into(), vec![0; 10 * MIB as usize]);
    assert_eq!(run(&s).await, EndState::Done);
    assert_eq!(
        s.fake.calls(),
        vec![
            "part_length 1",
            &format!("read /x/src/big@{}", 10 * MIB),
            "discard 1",
            "read /x/src/big@0",
            "write 1@0",
            "finish 1 file",
            "finish 0 dir",
        ]
    );

    let s = setup(
        "copy",
        None,
        vec![dir(""), file("big", 9 * MIB).state("started")],
    )
    .await;
    s.fake.hook(|call| {
        call.starts_with("read /x/src/big@")
            .then(|| fail_with("RANGE_NOT_SATISFIABLE"))
    });
    assert_eq!(run(&s).await, EndState::Partial);
    assert_eq!(
        items(&s.db).await[1],
        ("failed".into(), Some("CHANGED".into()))
    );
}

// ---- V7: going on from where Y's part ends ----

#[tokio::test(start_paused = true)]
async fn a_large_file_that_broke_off_goes_on_from_the_part_length() {
    let s = setup("copy", None, vec![dir(""), file("big", 9 * MIB)]).await;
    let mut once = true;
    s.fake.hook(move |call| {
        (call == "read /x/src/big@0" && std::mem::take(&mut once)).then_some(Act::Short(5 * MIB))
    });
    assert_eq!(run(&s).await, EndState::Done);
    assert_eq!(
        s.fake.calls(),
        vec![
            "read /x/src/big@0",
            "write 1@0",
            "part_length 1",
            &format!("read /x/src/big@{}", 5 * MIB),
            &format!("write 1@{}", 5 * MIB),
            "hash /x/src/big",
            "finish 1 file",
            "finish 0 dir",
        ]
    );
    assert_eq!(
        s.fake.y.lock().unwrap()["/y/in/src/big"],
        content(1, 9 * MIB)
    );
}

#[tokio::test(start_paused = true)]
async fn an_offset_mismatch_goes_on_from_the_length_answered() {
    let s = setup(
        "copy",
        None,
        vec![dir(""), file("big", 9 * MIB).state("started")],
    )
    .await;
    // The part grew after its length was asked for.
    let data = content(1, 9 * MIB);
    let parts = Arc::new(Mutex::new(Some(data[..2 * MIB as usize].to_vec())));
    let fake = s.fake.clone();
    s.fake.hook(move |call| {
        if call == format!("write 1@{MIB}")
            && let Some(grown) = parts.lock().unwrap().take()
        {
            fake.parts.lock().unwrap().insert("1".into(), grown);
        }
        None
    });
    s.fake
        .parts
        .lock()
        .unwrap()
        .insert("1".into(), data[..MIB as usize].to_vec());
    assert_eq!(run(&s).await, EndState::Done);
    let calls = s.fake.calls();
    assert_eq!(
        calls[..6],
        [
            "part_length 1".to_string(),
            format!("read /x/src/big@{MIB}"),
            format!("write 1@{MIB}"),
            format!("read /x/src/big@{}", 2 * MIB),
            format!("write 1@{}", 2 * MIB),
            "hash /x/src/big".to_string(),
        ]
    );
    assert_eq!(s.fake.y.lock().unwrap()["/y/in/src/big"], data);
}

// ---- V8 ----

#[tokio::test(start_paused = true)]
async fn some_files_failing_is_partial() {
    let s = setup(
        "copy",
        None,
        vec![
            dir(""),
            file("full", 9 * MIB),
            link("l", "/t"),
            file("ok", 10),
            file("taken", 9 * MIB),
        ],
    )
    .await;
    s.fake.hook(|call| match call {
        "write 1@0" => Some(fail_with("DISK_FULL")),
        "finish 2 link" => Some(fail_with("LINK_UNSUPPORTED")),
        "finish 4 file" => Some(fail_with("SKIPPED_NEW_CONFLICT")),
        _ => None,
    });
    assert_eq!(run(&s).await, EndState::Partial);
    assert_eq!(
        items(&s.db).await,
        vec![
            ("done".into(), None),
            ("failed".into(), Some("DISK_FULL".into())),
            ("failed".into(), Some("LINK_UNSUPPORTED".into())),
            ("done".into(), None),
            ("failed".into(), Some("SKIPPED_NEW_CONFLICT".into())),
        ]
    );
    let calls = s.fake.calls();
    assert!(calls.contains(&"discard 1".to_string()), "{calls:?}");
    assert!(calls.contains(&"discard 4".to_string()), "{calls:?}");
    let row = transfer(&s.db).await;
    assert_eq!(row.failed, 3);
    assert_eq!(row.done_files, 4);
    let error: String =
        s.db.call(|c| {
            c.query_row("SELECT error FROM transfer_items WHERE seq = 1", [], |r| {
                r.get(0)
            })
        })
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&error).unwrap(),
        serde_json::json!({"code": "DISK_FULL", "message": "disk_full"})
    );
}

#[tokio::test(start_paused = true)]
async fn every_item_failing_is_failed() {
    let s = setup("copy", None, vec![dir(""), file("a", 10), link("l", "/t")]).await;
    s.fake.hook(|call| match call {
        "put_small 1" => Some(fail_with("DISK_FULL")),
        "finish 2 link" => Some(fail_with("LINK_UNSUPPORTED")),
        "finish 0 dir" => Some(fail_with("PERMISSION_DENIED")),
        _ => None,
    });
    assert_eq!(run(&s).await, EndState::Failed);
    let row = transfer(&s.db).await;
    assert_eq!((row.state.as_str(), row.failed), ("failed", 3));
}

// ---- V13 ----

#[tokio::test(start_paused = true)]
async fn the_speed_is_the_last_10_seconds() {
    let mut speed = Speed::default();
    let start = tokio::time::Instant::now();
    speed.start(start, 0);
    assert_eq!(speed.rate(start + Duration::from_secs(1), MIB), None);
    for s in 1..=12 {
        speed.sample(start + Duration::from_secs(s), s * MIB);
    }
    let rate = speed
        .rate(start + Duration::from_secs(12), 12 * MIB)
        .unwrap();
    assert!(rate.abs_diff(MIB) <= MIB / 100, "{rate}");
    assert_eq!(eta(100 * MIB, 12 * MIB, Some(rate)), Some(88));
    assert_eq!(eta(10, 0, Some(3)), Some(4));
    assert_eq!(eta(10, 0, None), None);
    assert_eq!(eta(10, 0, Some(0)), None);
    speed.stop();
    assert_eq!(speed.rate(start + Duration::from_secs(13), 13 * MIB), None);
}

#[tokio::test(start_paused = true)]
async fn a_running_transfer_has_a_speed_after_2_seconds() {
    let s = setup("copy", None, vec![dir(""), file("big", 9 * MIB)]).await;
    let gate = Arc::new(Semaphore::new(0));
    let held = gate.clone();
    s.fake
        .hook(move |call| (call == "write 1@0").then(|| Act::Hold(held.clone())));
    let h = start(&s);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(h.speed(), None);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(h.speed(), Some(0));
    gate.add_permits(1);
    assert_eq!(to_end(h).await.0, EndState::Done);
}

#[tokio::test(start_paused = true)]
async fn bytes_that_arrive_are_told_within_2_seconds() {
    const SIZE: u64 = 12 * MIB;
    const LIMIT: Duration = Duration::from_secs(2);
    let s = setup("copy", None, vec![dir(""), file("big", SIZE)]).await;
    // Held once all bytes are sent, so the last of them must be told before the end tells them.
    let gate = Arc::new(Semaphore::new(0));
    let held = gate.clone();
    s.fake.hook(move |call| match call {
        "read /x/src/big@0" => Some(Act::Slow(Duration::from_millis(700))),
        "finish 1 file" => Some(Act::Hold(held.clone())),
        _ => None,
    });
    let mut h = start(&s);
    let mut arrived: Vec<(tokio::time::Instant, u64)> = Vec::new();
    // What a reader of the transfer sees at each `Progress`.
    let mut told: Vec<(tokio::time::Instant, u64)> = Vec::new();
    loop {
        tokio::select! {
            e = h.events.recv() => match e.unwrap() {
                RunEvent::Progress => {
                    let at = tokio::time::Instant::now();
                    told.push((at, transfer(&s.db).await.done_bytes as u64));
                }
                RunEvent::Ended(end) => {
                    assert_eq!(end, EndState::Done);
                    break;
                }
                _ => {}
            },
            _ = tokio::time::sleep(Duration::from_millis(10)) => {
                let now = tokio::time::Instant::now();
                let bytes = h.shared.progress().1;
                match arrived.last() {
                    Some((at, last)) if *last == bytes => {
                        if bytes == SIZE && now - *at > LIMIT {
                            gate.add_permits(1);
                        }
                    }
                    _ => arrived.push((now, bytes)),
                }
            }
        }
    }
    arrived.retain(|(_, bytes)| *bytes > 0);
    assert_eq!(arrived.len() as u64, SIZE / MIB, "{arrived:?}");
    for (at, bytes) in arrived {
        assert!(
            told.iter()
                .any(|(when, seen)| *when >= at && *when - at <= LIMIT && *seen >= bytes),
            "{bytes} at {at:?}: {told:?}"
        );
    }
}

// ---- V7: a file that keeps breaking off waits for its machine ----

fn interrupted() -> Act {
    Act::Fail(SideError::Interrupted("cut".into()))
}

#[tokio::test(start_paused = true)]
async fn a_file_that_keeps_breaking_off_waits_with_the_same_since() {
    let s = setup("copy", None, vec![dir(""), file("big", 9 * MIB)]).await;
    // Eight writes break off before writing anything, then they go through.
    let mut left = 8;
    s.fake.hook(move |call| {
        (call == "write 1@0" && left > 0).then(|| {
            left -= 1;
            interrupted()
        })
    });
    let (end, events) = to_end(start(&s)).await;
    assert_eq!(end, EndState::Done);
    let waits = s.fake.waits.lock().unwrap().clone();
    assert_eq!(waits.len(), 2, "{waits:?}");
    assert!(waits.iter().all(|(m, _)| m == Y));
    let (first, second) = (waits[0].1.unwrap(), waits[1].1.unwrap());
    assert_eq!(first.since, second.since);
    assert_eq!(
        events.iter().filter(|e| **e == RunEvent::Waiting).count(),
        2
    );
    let writes = s.fake.calls().iter().filter(|c| *c == "write 1@0").count();
    assert_eq!(writes, 9);
}

#[tokio::test(start_paused = true)]
async fn a_part_that_grows_starts_the_count_and_since_over() {
    let s = setup("copy", None, vec![dir(""), file("big", 9 * MIB)]).await;
    let data = content(1, 9 * MIB);
    let fake = s.fake.clone();
    let mut writes = 0;
    s.fake.hook(move |call| {
        if !call.starts_with("write 1@") {
            return None;
        }
        writes += 1;
        match writes {
            // Four breaks with nothing written: a wait.
            1..=4 => Some(interrupted()),
            // Then a MiB arrives before it breaks again.
            5 => {
                fake.parts
                    .lock()
                    .unwrap()
                    .insert("1".into(), data[..MIB as usize].to_vec());
                Some(interrupted())
            }
            // Three more with nothing written: another wait, from a new moment.
            6..=9 => Some(interrupted()),
            _ => None,
        }
    });
    assert_eq!(run(&s).await, EndState::Done);
    let waits = s.fake.waits.lock().unwrap().clone();
    assert_eq!(waits.len(), 2, "{waits:?}");
    assert_ne!(waits[0].1.unwrap().since, waits[1].1.unwrap().since);
    assert_eq!(
        s.fake.y.lock().unwrap()["/y/in/src/big"],
        content(1, 9 * MIB)
    );
}

// ---- V9: a move ----

fn three_files() -> Vec<Spec> {
    vec![dir(""), file("a", 10), file("b", 10), file("c", 10)]
}

#[tokio::test(start_paused = true)]
async fn a_move_trashes_each_original_once_it_arrived_and_the_top_last() {
    let s = setup("move", None, three_files()).await;
    assert_eq!(run(&s).await, EndState::Done);
    let calls = s.fake.calls();
    let at = |line: &str| {
        calls
            .iter()
            .position(|c| c == line)
            .unwrap_or_else(|| panic!("{line} in {calls:?}"))
    };
    assert!(at("put_small 1 end") < at("trash \"a\" entry=None forever=false"));
    assert!(at("put_small 2 end") < at("trash \"b\" entry=Some(\"E1\") forever=false"));
    assert!(at("put_small 3 end") < at("trash \"c\" entry=Some(\"E1\") forever=false"));
    assert_eq!(
        calls[calls.len() - 2..],
        [
            "finish 0 dir".to_string(),
            "trash \"\" entry=Some(\"E1\") forever=false".to_string(),
        ]
    );
    assert_eq!(states(&items(&s.db).await), vec!["done"; 4]);
    let entry: Option<String> =
        s.db.call(|c| {
            c.query_row("SELECT entry FROM transfer_items WHERE seq = 0", [], |r| {
                r.get(0)
            })
        })
        .await
        .unwrap();
    assert_eq!(entry.as_deref(), Some("E1"));
}

#[tokio::test(start_paused = true)]
async fn an_original_in_use_stays_and_its_file_failed() {
    let s = setup("move", None, three_files()).await;
    s.fake.hook(|call| match call {
        c if c.starts_with("trash \"b\"") => Some(fail_with("IN_USE")),
        c if c.starts_with("trash \"\"") => Some(fail_with("NOT_EMPTY")),
        _ => None,
    });
    assert_eq!(run(&s).await, EndState::Partial);
    assert_eq!(
        items(&s.db).await,
        vec![
            ("done".into(), None),
            ("done".into(), None),
            ("failed".into(), Some("IN_USE".into())),
            ("done".into(), None),
        ]
    );
    assert_eq!(transfer(&s.db).await.failed, 1);
    // Y has every file.
    assert_eq!(s.fake.y.lock().unwrap().len(), 3);
}

#[tokio::test(start_paused = true)]
async fn an_original_whose_copy_failed_stays() {
    let s = setup("move", None, three_files()).await;
    s.fake.hook(|call| match call {
        "put_small 2" => Some(fail_with("DISK_FULL")),
        // What X answers while `b` is still in the top.
        c if c.starts_with("trash \"\"") => Some(fail_with("NOT_EMPTY")),
        _ => None,
    });
    assert_eq!(run(&s).await, EndState::Partial);
    let trashed: Vec<String> = s
        .fake
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("trash"))
        .collect();
    assert_eq!(
        trashed,
        vec![
            "trash \"a\" entry=None forever=false",
            "trash \"c\" entry=Some(\"E1\") forever=false",
            "trash \"\" entry=Some(\"E1\") forever=false",
        ]
    );
    assert_eq!(
        items(&s.db).await,
        vec![
            ("done".into(), None),
            ("done".into(), None),
            ("failed".into(), Some("DISK_FULL".into())),
            ("done".into(), None),
        ]
    );
    assert_eq!(transfer(&s.db).await.failed, 1);
}

#[tokio::test(start_paused = true)]
async fn without_a_trash_the_answer_says_delete_or_keep() {
    let plan = || vec![dir("").trash(Some(false)), file("a", 10), file("b", 10)];
    let s = setup("move", Some("delete"), plan()).await;
    assert_eq!(run(&s).await, EndState::Done);
    let trashed: Vec<String> = s
        .fake
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("trash"))
        .collect();
    assert_eq!(
        trashed,
        vec![
            "trash \"a\" entry=None forever=true",
            "trash \"b\" entry=None forever=true",
            "trash \"\" entry=None forever=true",
        ]
    );

    let s = setup("move", Some("keep"), plan()).await;
    assert_eq!(run(&s).await, EndState::Done);
    assert!(!s.fake.calls().iter().any(|c| c.starts_with("trash")));
    assert_eq!(states(&items(&s.db).await), vec!["done"; 3]);
}

#[tokio::test(start_paused = true)]
async fn a_moved_file_at_the_top_goes_whole() {
    let s = setup("move", None, vec![file("", 10)]).await;
    s.fake.add_x("/x/src", content(0, 10), MTIME);
    assert_eq!(run(&s).await, EndState::Done);
    assert_eq!(
        s.fake.calls(),
        vec![
            "read /x/src@0",
            "put_small 0",
            "put_small 0 end",
            "trash \"\" entry=None forever=false",
        ]
    );
}

// ---- V10: cancelling ----

#[tokio::test(start_paused = true)]
async fn cancelling_drops_the_large_part_and_keeps_what_is_done() {
    let s = setup(
        "move",
        None,
        vec![dir(""), file("a", 10), file("big", 9 * MIB)],
    )
    .await;
    let gate = Arc::new(Semaphore::new(0));
    let held = gate.clone();
    s.fake
        .hook(move |call| (call == "write 2@0").then(|| Act::Hold(held.clone())));
    let cancel = CancellationToken::new();
    let h = runner(&s).start(T.to_string(), cancel.clone());
    while !s.fake.calls().contains(&"write 2@0".to_string()) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    cancel.cancel();
    let (end, _) = to_end(h).await;
    assert_eq!(end, EndState::Cancelled);
    let calls = s.fake.calls();
    assert_eq!(calls.last().map(String::as_str), Some("discard 2"));
    assert!(calls.contains(&"trash \"a\" entry=None forever=false".to_string()));
    assert!(
        !calls
            .iter()
            .any(|c| c.starts_with("trash \"big\"") || c.starts_with("trash \"\""))
    );
    assert_eq!(states(&items(&s.db).await), vec!["todo", "done", "started"]);
    let row = transfer(&s.db).await;
    assert_eq!(row.state, "cancelled");
    assert_eq!(row.ended, Some(NOW * 1000));
    s.fake.assert_no_overlap();
}

async fn discards(db: &Db) -> Vec<(String, String, String)> {
    db.call(|c| {
        let mut stmt = c.prepare("SELECT machine, id, dest FROM transfer_discards")?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect()
    })
    .await
    .unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_part_on_a_machine_that_cannot_be_reached_is_noted_to_drop() {
    let s = setup("copy", None, vec![dir(""), file("big", 9 * MIB)]).await;
    let down = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let is_down = down.clone();
    s.fake.hook(move |call| {
        let offline = Act::Fail(SideError::Machine(LinkError::MachineOffline));
        match call {
            "write 1@0" => {
                is_down.store(true, std::sync::atomic::Ordering::SeqCst);
                Some(offline)
            }
            "side m1" if is_down.load(std::sync::atomic::Ordering::SeqCst) => Some(offline),
            _ => None,
        }
    });
    *s.fake.wait_gate.lock().unwrap() = Some(Arc::new(tokio::sync::Notify::new()));
    let cancel = CancellationToken::new();
    let mut h = runner(&s).start(T.to_string(), cancel.clone());
    assert_eq!(h.events.recv().await, Some(RunEvent::Running));
    assert_eq!(h.events.recv().await, Some(RunEvent::Waiting));
    cancel.cancel();
    assert_eq!(to_end(h).await.0, EndState::Cancelled);
    let id = format!("{T}-1");
    assert_eq!(
        discards(&s.db).await,
        vec![(Y.to_string(), id, "/y/in/src/big".to_string())]
    );
}

#[tokio::test(start_paused = true)]
async fn cancelling_a_small_file_drops_nothing() {
    let s = setup("copy", None, vec![dir(""), file("a", 10)]).await;
    let gate = Arc::new(Semaphore::new(0));
    let held = gate.clone();
    s.fake
        .hook(move |call| (call == "put_small 1").then(|| Act::Hold(held.clone())));
    let cancel = CancellationToken::new();
    let h = runner(&s).start(T.to_string(), cancel.clone());
    while !s.fake.calls().contains(&"put_small 1".to_string()) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    cancel.cancel();
    assert_eq!(to_end(h).await.0, EndState::Cancelled);
    assert!(!s.fake.calls().iter().any(|c| c.starts_with("discard")));
    assert!(discards(&s.db).await.is_empty());
}

// ---- V11: a machine that cannot be used ----

/// Machines that are offline until `up` is set.
struct Links {
    up: std::sync::atomic::AtomicBool,
    asked: Mutex<Vec<tokio::time::Instant>>,
    connected: Mutex<Vec<tokio::time::Instant>>,
}

impl Links {
    fn new(up: bool) -> Arc<Links> {
        Arc::new(Links {
            up: std::sync::atomic::AtomicBool::new(up),
            asked: Mutex::default(),
            connected: Mutex::default(),
        })
    }
}

#[async_trait::async_trait]
impl crate::transfers::wait::Probe for Links {
    async fn reason(&self, _m: &crate::machines::MachineId) -> Option<crate::transfers::wait::Why> {
        (!self.up.load(std::sync::atomic::Ordering::SeqCst))
            .then_some(crate::transfers::wait::Why::Offline)
    }

    async fn connect(&self, _m: &crate::machines::MachineId) {
        self.connected
            .lock()
            .unwrap()
            .push(tokio::time::Instant::now());
    }
}

#[async_trait::async_trait]
impl crate::transfers::wait::Links for Links {
    async fn client(&self, _m: &crate::machines::MachineId) -> Result<TransferClient, LinkError> {
        self.asked.lock().unwrap().push(tokio::time::Instant::now());
        if self.up.load(std::sync::atomic::Ordering::SeqCst) {
            Ok(TransferClient::for_test("http://127.0.0.1:1"))
        } else {
            Err(LinkError::MachineOffline)
        }
    }
}

/// The fake machines, with the waits of the default waiter.
struct WaiterSides {
    fake: Arc<Fake>,
    waiter: crate::transfers::wait::Waiter,
}

#[async_trait::async_trait]
impl super::side::Sides for WaiterSides {
    async fn side(&self, m: &crate::machines::MachineId) -> Result<Arc<dyn Side>, SideError> {
        FakeSides(self.fake.clone()).side(m).await
    }

    async fn wait(
        &self,
        t: &crate::transfers::TransferId,
        m: &crate::machines::MachineId,
        cancel: &CancellationToken,
        broke: Option<super::side::BrokeOff>,
    ) -> Result<Arc<dyn Side>, crate::transfers::wait::Cancelled> {
        match broke {
            None => self.waiter.until_usable(t, m, cancel).await?,
            Some(b) => {
                self.waiter
                    .until_usable_after_breaks(t, m, cancel, b.since)
                    .await?
            }
        };
        Ok(self.fake.clone())
    }
}

async fn wait_json(db: &Db) -> Option<serde_json::Value> {
    transfer(db)
        .await
        .wait
        .map(|w| serde_json::from_str(&w).unwrap())
}

#[tokio::test(start_paused = true)]
async fn a_machine_that_goes_away_is_waited_for_and_the_file_goes_on() {
    let s = setup("copy", None, vec![dir(""), file("big", 9 * MIB)]).await;
    let mut lengths = 0;
    s.fake.hook(move |call| match call {
        "read /x/src/big@0" => Some(Act::Short(5 * MIB)),
        "part_length 1" => {
            lengths += 1;
            (lengths == 1).then_some(Act::Fail(SideError::Machine(LinkError::MachineOffline)))
        }
        _ => None,
    });
    let links = Links::new(false);
    let changes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let changed = changes.clone();
    let sides = WaiterSides {
        fake: s.fake.clone(),
        waiter: crate::transfers::wait::Waiter::new(
            s.db.clone(),
            links.clone(),
            Arc::new(move |_: &crate::transfers::TransferId| {
                changed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }),
            Arc::new(|_: &crate::transfers::TransferId| {}),
        ),
    };
    let r = Runner::new(
        s.db.clone(),
        Arc::new(sides),
        Arc::new(ManualClock::new(NOW)),
    );
    let mut h = r.start(T.to_string(), CancellationToken::new());
    loop {
        match h.events.recv().await.unwrap() {
            RunEvent::Waiting => break,
            RunEvent::Progress | RunEvent::Running => {}
            e => panic!("{e:?}"),
        }
    }
    assert_eq!(transfer(&s.db).await.state, "waiting");
    assert_eq!(
        wait_json(&s.db).await,
        Some(serde_json::json!({"machine": "m1", "why": "offline", "need": null}))
    );
    let waited = tokio::time::Instant::now();
    tokio::time::sleep(Duration::from_secs(62)).await;
    let connected: Vec<u64> = links
        .connected
        .lock()
        .unwrap()
        .iter()
        .map(|at| at.duration_since(waited).as_secs())
        .collect();
    assert_eq!(
        connected,
        vec![0, 60],
        "connected at once, then a minute later"
    );
    assert!(
        links.asked.lock().unwrap().is_empty(),
        "no link while offline"
    );
    // The reason was written already.
    assert_eq!(changes.load(std::sync::atomic::Ordering::SeqCst), 0);
    links.up.store(true, std::sync::atomic::Ordering::SeqCst);
    loop {
        match h.events.recv().await.unwrap() {
            RunEvent::Resumed => break,
            RunEvent::Progress => {}
            e => panic!("{e:?}"),
        }
    }
    let row = transfer(&s.db).await;
    assert_eq!((row.state.as_str(), row.wait), ("queued", None));
    let before = s.fake.calls().len();
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(s.fake.calls().len(), before, "nothing runs before its turn");
    assert_eq!(transfer(&s.db).await.state, "queued");
    h.resume();
    assert_eq!(to_end(h).await.0, EndState::Done);
    let calls = s.fake.calls();
    assert_eq!(
        calls[before..],
        [
            "part_length 1".to_string(),
            format!("read /x/src/big@{}", 5 * MIB),
            format!("write 1@{}", 5 * MIB),
            "hash /x/src/big".to_string(),
            "finish 1 file".to_string(),
            "finish 0 dir".to_string(),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn cancelling_while_waiting_ends_cancelled() {
    let s = setup("copy", None, vec![dir(""), file("big", 9 * MIB)]).await;
    s.fake.hook(|call| {
        (call == "write 1@0").then_some(Act::Fail(SideError::Machine(LinkError::Updating)))
    });
    *s.fake.wait_gate.lock().unwrap() = Some(Arc::new(tokio::sync::Notify::new()));
    let cancel = CancellationToken::new();
    let mut h = runner(&s).start(T.to_string(), cancel.clone());
    assert_eq!(h.events.recv().await, Some(RunEvent::Running));
    assert_eq!(h.events.recv().await, Some(RunEvent::Waiting));
    assert_eq!(
        wait_json(&s.db).await,
        Some(serde_json::json!({"machine": "m1", "why": "updating", "need": null}))
    );
    cancel.cancel();
    assert_eq!(to_end(h).await.0, EndState::Cancelled);
    assert_eq!(transfer(&s.db).await.state, "cancelled");
}

// ---- V12: going on from the states written ----

#[tokio::test(start_paused = true)]
async fn a_transfer_goes_on_from_its_item_states() {
    let s = setup(
        "copy",
        None,
        vec![
            dir(""),
            file("a", 10).state("done"),
            file("b", 10).state("failed"),
            dir("d"),
            file("d/x", 10).state("done"),
            file("big1", 9 * MIB).state("started"),
            file("big2", 9 * MIB).state("finishing"),
        ],
    )
    .await;
    s.fake
        .parts
        .lock()
        .unwrap()
        .insert("5".into(), content(5, 9 * MIB)[..2 * MIB as usize].to_vec());
    s.fake
        .parts
        .lock()
        .unwrap()
        .insert("6".into(), content(6, 9 * MIB));
    assert_eq!(run(&s).await, EndState::Partial);
    assert_eq!(
        s.fake.calls(),
        vec![
            "finish 3 dir".to_string(),
            "part_length 5".to_string(),
            format!("read /x/src/big1@{}", 2 * MIB),
            format!("write 5@{}", 2 * MIB),
            "hash /x/src/big1".to_string(),
            "finish 5 file".to_string(),
            // Its hash is not kept: X's is asked for, then it is put in place.
            "hash /x/src/big2".to_string(),
            "finish 6 file".to_string(),
            "finish 0 dir".to_string(),
        ]
    );
    let row = transfer(&s.db).await;
    assert_eq!(row.done_files, 5);
    assert_eq!(row.done_bytes, (30 + 18 * MIB) as i64);
}

#[tokio::test(start_paused = true)]
async fn a_placed_original_of_a_move_goes_to_the_trash() {
    let s = setup(
        "move",
        None,
        vec![dir(""), file("a", 10).state("placed"), file("b", 10)],
    )
    .await;
    assert_eq!(run(&s).await, EndState::Done);
    let calls = s.fake.calls();
    assert_eq!(calls[0], "trash \"a\" entry=None forever=false");
    assert!(!calls.contains(&"read /x/src/a@0".to_string()));
}

// ---- V22: the rules of the requests ----

#[tokio::test(start_paused = true)]
async fn every_request_after_an_error_takes_the_side_again() {
    let s = setup(
        "copy",
        None,
        vec![dir(""), file("big", 9 * MIB), link("l", "/t")],
    )
    .await;
    let (mut reads, mut finishes, mut links) = (0, 0, 0);
    s.fake.hook(move |call| match call {
        "read /x/src/big@0" => {
            reads += 1;
            (reads == 1).then_some(Act::Short(MIB))
        }
        "finish 1 file" => {
            finishes += 1;
            (finishes == 1).then(|| Act::Fail(SideError::item("HASH_MISMATCH", "x")))
        }
        "finish 2 link" => {
            links += 1;
            (links == 1).then_some(Act::Fail(SideError::Machine(LinkError::MachineOffline)))
        }
        _ => None,
    });
    assert_eq!(run(&s).await, EndState::Done);
    let all = s.fake.all_calls();
    for (n, call) in all.iter().enumerate() {
        if call.starts_with("side ") || call.starts_with("wait ") || call.ends_with(" end") {
            continue;
        }
        assert!(
            n > 0 && all[n - 1].starts_with("side "),
            "{call} without its side: {all:?}"
        );
    }
    assert!(all.iter().any(|c| c.starts_with("wait m1")), "{all:?}");
}

#[tokio::test(start_paused = true)]
async fn what_is_in_a_kept_folder_goes_under_its_new_name() {
    let s = setup(
        "copy",
        None,
        vec![
            dir(""),
            dir("d").answer("keep"),
            file("d/a", 10),
            file("d/big", 9 * MIB),
        ],
    )
    .await;
    let path = s._dir.path().join(crate::store::DB_FILE);
    let seen = Arc::new(Mutex::new(None));
    let saw = seen.clone();
    s.fake.hook(move |call| match call {
        "finish 1 dir" => Some(Act::Placed("/y/in/src/d (2)".into())),
        "read /x/src/d/a@0" => {
            let conn = rusqlite::Connection::open(&path).unwrap();
            let rel: String = conn
                .query_row(
                    "SELECT dest_rel FROM transfer_items WHERE seq = 2",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            saw.lock().unwrap().get_or_insert(rel);
            None
        }
        _ => None,
    });
    assert_eq!(run(&s).await, EndState::Done);
    assert_eq!(seen.lock().unwrap().as_deref(), Some("src/d (2)/a"));
    let keys: Vec<String> = s.fake.y.lock().unwrap().keys().cloned().collect();
    assert!(keys.contains(&"/y/in/src/d (2)/a".to_string()), "{keys:?}");
    assert!(
        keys.contains(&"/y/in/src/d (2)/big".to_string()),
        "{keys:?}"
    );
    let saved: Vec<(Option<String>, String)> =
        s.db.call(|c| {
            let mut stmt =
                c.prepare("SELECT saved_as, dest_rel FROM transfer_items ORDER BY seq")?;
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })
        .await
        .unwrap();
    assert_eq!(
        saved,
        vec![
            (None, "src".to_string()),
            (Some("src/d (2)".to_string()), "src/d".to_string()),
            (None, "src/d (2)/a".to_string()),
            (None, "src/d (2)/big".to_string()),
        ]
    );
    // The folder was made first, then its time set once what is in it was done.
    let calls = s.fake.calls();
    assert_eq!(calls.iter().filter(|c| *c == "finish 1 dir").count(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_small_file_that_grew_and_changed_again_fails_as_changed() {
    let s = setup("copy", None, vec![dir(""), file("a", 10)]).await;
    // It is a large file by now, and it changes once more while it is sent.
    s.fake.add_x("/x/src/a", content(1, 9 * MIB), MTIME + 1);
    let mut reads = 0;
    s.fake.hook(move |call| {
        (call == "read /x/src/a@0").then(|| {
            reads += 1;
            Act::Headers(9 * MIB, MTIME + reads)
        })
    });
    assert_eq!(run(&s).await, EndState::Partial);
    assert_eq!(
        items(&s.db).await[1],
        ("failed".into(), Some("CHANGED".into()))
    );
    let reads = s
        .fake
        .calls()
        .iter()
        .filter(|c| *c == "read /x/src/a@0")
        .count();
    assert_eq!(reads, 2);
}

#[tokio::test(start_paused = true)]
async fn a_large_file_at_y_counts_while_its_original_goes() {
    let s = setup("move", None, vec![dir(""), file("big", 9 * MIB)]).await;
    let gate = Arc::new(Semaphore::new(0));
    let held = gate.clone();
    s.fake.hook(move |call| {
        call.starts_with("trash \"big\"")
            .then(|| Act::Hold(held.clone()))
    });
    let h = start(&s);
    while !s
        .fake
        .calls()
        .iter()
        .any(|c| c.starts_with("trash \"big\""))
    {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(transfer(&s.db).await.done_bytes, (9 * MIB) as i64);
    gate.add_permits(1);
    assert_eq!(to_end(h).await.0, EndState::Done);
    assert_eq!(transfer(&s.db).await.done_bytes, (9 * MIB) as i64);
}

#[tokio::test(start_paused = true)]
async fn a_changed_small_file_started_again_after_a_wait_keeps_its_new_plan() {
    let s = setup("copy", None, vec![dir(""), file("a", 10), file("b", 10)]).await;
    s.fake.add_x("/x/src/a", content(1, 12), MTIME + 1);
    // `a`, read again after its change, is under way when `b` finds Y gone: `b` is held
    // until then, and `a` until it is dropped.
    let (a_gate, b_gate) = (Arc::new(Semaphore::new(0)), Arc::new(Semaphore::new(0)));
    let (mut a_puts, mut b_reads, mut b_puts) = (0, 0, 0);
    s.fake.hook(move |call| match call {
        "read /x/src/b@0" => {
            b_reads += 1;
            (b_reads == 1).then(|| Act::Hold(b_gate.clone()))
        }
        "put_small 1" => {
            a_puts += 1;
            (a_puts == 1).then(|| {
                b_gate.add_permits(1);
                Act::Hold(a_gate.clone())
            })
        }
        "put_small 2" => {
            b_puts += 1;
            (b_puts == 1).then_some(Act::Fail(SideError::Machine(LinkError::MachineOffline)))
        }
        _ => None,
    });
    assert_eq!(run(&s).await, EndState::Done);
    assert_eq!(states(&items(&s.db).await), vec!["done"; 3]);
    assert_eq!(s.fake.y.lock().unwrap()["/y/in/src/a"], content(1, 12));
    assert!(s.fake.calls().iter().any(|c| c.starts_with("wait m1")));
}

#[tokio::test(start_paused = true)]
async fn the_bytes_of_a_transfer_follow_files_that_changed() {
    let s = setup(
        "copy",
        None,
        vec![dir(""), file("a", 10), file("big", 9 * MIB)],
    )
    .await;
    // The small one got shorter and the large one longer since the plan.
    s.fake.add_x("/x/src/a", content(1, 7), MTIME + 1);
    s.fake
        .add_x("/x/src/big", content(2, 9 * MIB + 100), MTIME + 1);
    assert_eq!(run(&s).await, EndState::Done);
    let (bytes, done_bytes): (i64, i64) =
        s.db.call(|c| {
            c.query_row("SELECT bytes, done_bytes FROM transfers", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
        })
        .await
        .unwrap();
    assert_eq!(bytes, (7 + 9 * MIB + 100) as i64);
    assert_eq!(done_bytes, bytes);
}

#[tokio::test(start_paused = true)]
async fn a_changed_small_file_that_fails_counts_at_its_new_size() {
    let s = setup("copy", None, vec![dir(""), file("a", 10)]).await;
    s.fake.add_x("/x/src/a", content(1, 7), MTIME + 1);
    s.fake
        .hook(|call| (call == "put_small 1").then(|| fail_with("DISK_FULL")));
    assert_eq!(run(&s).await, EndState::Partial);
    let (bytes, done_bytes): (i64, i64) =
        s.db.call(|c| {
            c.query_row("SELECT bytes, done_bytes FROM transfers", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
        })
        .await
        .unwrap();
    assert_eq!((bytes, done_bytes), (7, 7));
}

#[tokio::test(start_paused = true)]
async fn a_moved_top_stays_when_a_folder_in_it_did_not_arrive() {
    let s = setup("move", None, vec![dir(""), dir("d"), file("a", 10)]).await;
    s.fake
        .hook(|call| (call == "finish 1 dir").then(|| fail_with("PERMISSION_DENIED")));
    assert_eq!(run(&s).await, EndState::Partial);
    let row = transfer(&s.db).await;
    assert_eq!((row.state.as_str(), row.failed), ("partial", 1));
    let calls = s.fake.calls();
    assert!(
        calls.contains(&"trash \"a\" entry=None forever=false".to_string()),
        "{calls:?}"
    );
    assert!(
        !calls.iter().any(|c| c.starts_with("trash \"\"")),
        "{calls:?}"
    );
    assert_eq!(
        items(&s.db).await[1],
        ("failed".into(), Some("PERMISSION_DENIED".into()))
    );
}

#[tokio::test(start_paused = true)]
async fn a_large_file_cut_to_nothing_arrives_empty() {
    let s = setup("copy", None, vec![dir(""), file("big", 9 * MIB)]).await;
    s.fake.add_x("/x/src/big", Vec::new(), MTIME + 1);
    assert_eq!(run(&s).await, EndState::Done);
    assert_eq!(
        s.fake.calls(),
        vec![
            "read /x/src/big@0",
            "discard 1",
            "read /x/src/big@0",
            "write 1@0",
            "finish 1 file",
            "finish 0 dir",
        ]
    );
    assert_eq!(s.fake.y.lock().unwrap()["/y/in/src/big"], Vec::<u8>::new());
}

#[tokio::test(start_paused = true)]
async fn cancelling_while_a_failed_part_is_dropped_notes_it() {
    let s = setup("copy", None, vec![dir(""), file("big", 9 * MIB)]).await;
    let gate = Arc::new(Semaphore::new(0));
    let held = gate.clone();
    let down = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let is_down = down.clone();
    let mut discards = 0;
    s.fake.hook(move |call| match call {
        "write 1@0" => Some(fail_with("DISK_FULL")),
        "discard 1" => {
            discards += 1;
            (discards == 1).then(|| Act::Hold(held.clone()))
        }
        "side m1" if is_down.load(std::sync::atomic::Ordering::SeqCst) => {
            Some(Act::Fail(SideError::Machine(LinkError::MachineOffline)))
        }
        _ => None,
    });
    let cancel = CancellationToken::new();
    let h = runner(&s).start(T.to_string(), cancel.clone());
    while !s.fake.calls().contains(&"discard 1".to_string()) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    down.store(true, std::sync::atomic::Ordering::SeqCst);
    cancel.cancel();
    assert_eq!(to_end(h).await.0, EndState::Cancelled);
    assert_eq!(
        discards_of(&s.db).await,
        vec![(Y.to_string(), format!("{T}-1"), "/y/in/src/big".to_string())]
    );
    gate.add_permits(1);
}

async fn discards_of(db: &Db) -> Vec<(String, String, String)> {
    db.call(|c| {
        let mut stmt = c.prepare("SELECT machine, id, dest FROM transfer_discards")?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect()
    })
    .await
    .unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_link_that_stays_up_while_requests_fail_is_asked_every_5_seconds() {
    let s = setup("copy", None, vec![dir(""), file("big", 9 * MIB)]).await;
    let mut writes = 0;
    s.fake.hook(move |call| {
        (call == "write 1@0").then(|| {
            writes += 1;
            (writes <= 3).then_some(Act::Fail(SideError::Machine(LinkError::MachineOffline)))
        })?
    });
    let links = Links::new(true);
    let sides = WaiterSides {
        fake: s.fake.clone(),
        waiter: crate::transfers::wait::Waiter::new(
            s.db.clone(),
            links,
            Arc::new(|_: &crate::transfers::TransferId| {}),
            Arc::new(|_: &crate::transfers::TransferId| {}),
        ),
    };
    let r = Runner::new(
        s.db.clone(),
        Arc::new(sides),
        Arc::new(ManualClock::new(NOW)),
    );
    let mut h = r.start(T.to_string(), CancellationToken::new());
    let mut waiting = Vec::new();
    loop {
        match h.events.recv().await.unwrap() {
            RunEvent::Waiting => waiting.push(tokio::time::Instant::now()),
            RunEvent::Resumed => h.resume(),
            RunEvent::Ended(end) => {
                assert_eq!(end, EndState::Done);
                break;
            }
            RunEvent::Progress | RunEvent::Running => {}
        }
    }
    assert_eq!(waiting.len(), 3);
    for pair in waiting.windows(2) {
        assert!(pair[1] - pair[0] >= Duration::from_secs(5), "{waiting:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_original_already_gone_when_its_trash_is_sent_again_is_done() {
    let s = setup("move", None, three_files()).await;
    let mut tries = 0;
    s.fake.hook(move |call| {
        call.starts_with("trash \"b\"").then(|| {
            tries += 1;
            if tries == 1 {
                // It went, but the answer was lost.
                Act::Fail(SideError::Interrupted("cut".into()))
            } else {
                fail_with("ITEM_GONE")
            }
        })
    });
    assert_eq!(run(&s).await, EndState::Done);
    assert_eq!(states(&items(&s.db).await), vec!["done"; 4]);
    assert!(s.fake.calls().iter().any(|c| c.starts_with("trash \"\"")));

    // Gone at the first send is the item's own error.
    let s = setup("move", None, three_files()).await;
    s.fake.hook(|call| {
        call.starts_with("trash \"b\"")
            .then(|| fail_with("ITEM_GONE"))
    });
    assert_eq!(run(&s).await, EndState::Partial);
    assert_eq!(
        items(&s.db).await[2],
        ("failed".into(), Some("ITEM_GONE".into()))
    );

    // A placed original whose trash was sent before the run stopped.
    let s = setup(
        "move",
        None,
        vec![dir(""), file("a", 10).state("placed"), file("b", 10)],
    )
    .await;
    s.fake.hook(|call| {
        call.starts_with("trash \"a\"")
            .then(|| fail_with("ITEM_GONE"))
    });
    assert_eq!(run(&s).await, EndState::Done);
    assert_eq!(states(&items(&s.db).await), vec!["done"; 3]);
}
