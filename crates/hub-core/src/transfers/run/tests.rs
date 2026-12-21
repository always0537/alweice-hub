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
use crate::files::transfer::source::{PlanItem, PlanLine, Top};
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
