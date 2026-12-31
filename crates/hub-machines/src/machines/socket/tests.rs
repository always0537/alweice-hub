use std::cell::{Cell, RefCell};
use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use futures_util::future::ready;
use futures_util::sink;
use tokio::sync::{Semaphore, mpsc};
use tokio_tungstenite::tungstenite::protocol::CloseFrame;

use super::super::tests::{harness, m1, row};
use super::*;
use crate::launches::Kind;

const NO_PASSWORD: &[u8] = br#"{"error":{"code":"NO_PASSWORD","message":"x"}}"#;

fn target(token: &str) -> Target {
    Target {
        base: "http://127.0.0.1:4100".to_string(),
        host: "127.0.0.1:7800".to_string(),
        token: token.to_string(),
    }
}

fn up() -> Route {
    let Target { base, host, token } = target("t");
    Route::Up { base, host, token }
}

#[test]
fn the_remote_gets_only_what_it_needs() {
    let to = target("remote-token");
    let path = "/api/terminals/t1/socket?x=1";
    let sent_with = |launch: Option<&'static str>| {
        let launch = launch.map(|launch| {
            let name = HeaderName::from_static("x-alweice-launch");
            (name, HeaderValue::from_static(launch))
        });
        upgrade_request(&to, "127.0.0.1:4100", path, for_a_browser(launch)).unwrap()
    };
    let request = sent_with(Some("the-launch"));
    assert_eq!(
        request.uri().to_string(),
        "ws://127.0.0.1:4100/api/terminals/t1/socket?x=1"
    );
    let mut sent: Vec<(&str, &str)> = request
        .headers()
        .iter()
        .map(|(name, value)| (name.as_str(), value.to_str().unwrap()))
        .filter(|(name, _)| *name != "sec-websocket-key")
        .collect();
    sent.sort();
    assert_eq!(
        sent,
        [
            ("authorization", "Bearer remote-token"),
            ("connection", "Upgrade"),
            ("host", "127.0.0.1:7800"),
            ("sec-websocket-version", "13"),
            ("upgrade", "websocket"),
            ("x-alweice-launch", "the-launch"),
            ("x-alweice-via", "browser"),
        ]
    );
    let without = sent_with(None);
    assert!(!without.headers().contains_key("x-alweice-launch"));
}

#[test]
fn an_offline_machine_says_so() {
    let code = |is_listed, route| target_of(is_listed, route).err().map(NotOpened::code);
    assert_eq!(code(true, up()), None);
    assert_eq!(code(true, Route::Offline), Some(4409));
    assert_eq!(code(true, Route::Incompatible), Some(4409));
    assert_eq!(code(false, Route::Offline), Some(4404));
}

#[tokio::test]
async fn the_reason_comes_through() {
    let closed_with = |code: Option<u16>| {
        let frame = code.map(|code| CloseFrame {
            code: code.into(),
            reason: "".into(),
        });
        let from_remote = stream::iter([heard_from_remote(Ok(Message::Close(frame)))]);
        let from_browser = stream::pending::<Heard<Message>>();
        pass_both_ways(from_browser, sink::drain(), from_remote, sink::drain())
    };
    for code in [1001, 4404, 4410] {
        assert_eq!(closed_with(Some(code)).await, Some(code));
    }
    for code in [1000, 1011, 4401, 4409, 4423] {
        assert_eq!(closed_with(Some(code)).await, Some(1001), "{code}");
    }
    assert_eq!(closed_with(None).await, Some(1001));

    let lost = tungstenite::Error::ConnectionClosed;
    assert_eq!(heard_from_remote(Err(lost)), Heard::Closed(None));
    let ended = stream::empty::<Heard<ws::Message>>();
    let from_browser = stream::pending::<Heard<Message>>();
    let code = pass_both_ways(from_browser, sink::drain(), ended, sink::drain()).await;
    assert_eq!(code, Some(1001));
}

#[tokio::test]
async fn the_reason_comes_through_after_a_send_that_failed() {
    let typed = stream::iter([Heard::Message(Message::text("x"))]);
    let gone = sink::unfold((), |(), _: Message| ready(Err::<(), ()>(())));
    let closed = stream::once(async {
        tokio::task::yield_now().await;
        Heard::<ws::Message>::Closed(Some(4410))
    });
    let code = pass_both_ways(typed, pin!(gone), pin!(closed), sink::drain()).await;
    assert_eq!(code, Some(4410));
}

#[tokio::test]
async fn a_browser_that_leaves_is_told_nothing() {
    let left = stream::iter([heard_from_browser(Ok(ws::Message::Close(None)))]);
    let from_remote = stream::pending::<Heard<ws::Message>>();
    let code = pass_both_ways(left, sink::drain(), from_remote, sink::drain()).await;
    assert_eq!(code, None);
}

async fn opened_after(answers: &[Result<(), NotOpened>], renews: bool) -> (Option<u16>, usize) {
    let token = RefCell::new("old");
    let tried = Cell::new(0);
    let opened = open_with_a_new_token(
        || Ok(target(&token.borrow())),
        |to| {
            let nth = tried.replace(tried.get() + 1);
            assert_eq!(to.token, ["old", "new"][nth]);
            ready(answers[nth])
        },
        || {
            token.replace("new");
            ready(renews)
        },
    )
    .await;
    (opened.err().map(NotOpened::code), tried.get())
}

#[tokio::test]
async fn a_renewed_token_is_tried_once() {
    let refusals = [
        (StatusCode::UNAUTHORIZED, &b""[..]),
        (StatusCode::LOCKED, b""),
        (StatusCode::FORBIDDEN, NO_PASSWORD),
    ];
    for (status, body) in refusals {
        let refused = Err(NotOpened::of(status, body));
        assert_eq!(opened_after(&[refused, Ok(())], true).await, (None, 2));
        let twice = opened_after(&[refused, refused], true).await;
        assert_eq!(twice, (Some(4409), 2), "{status}");
        let not_renewed = opened_after(&[refused], false).await;
        assert_eq!(not_renewed, (Some(4409), 1), "{status}");
    }
    for (status, code) in [
        (StatusCode::NOT_FOUND, 4404),
        (StatusCode::FORBIDDEN, 1001),
        (StatusCode::INTERNAL_SERVER_ERROR, 1001),
    ] {
        let failed = Err(NotOpened::of(status, b""));
        let once = opened_after(&[failed], true).await;
        assert_eq!(once, (Some(code), 1), "{status}");
    }
}

#[tokio::test]
async fn nothing_is_kept_for_a_side_that_reads_nothing() {
    let read = Arc::new(AtomicUsize::new(0));
    let counted = read.clone();
    let from = stream::iter(0..5).map(move |n| {
        counted.fetch_add(1, Ordering::SeqCst);
        Heard::Message(n)
    });
    let reads = Arc::new(Semaphore::new(0));
    let (got, mut gets) = mpsc::unbounded_channel();
    let slow = sink::unfold((reads.clone(), got), |(reads, got), n: i32| async move {
        reads.acquire().await.unwrap().forget();
        got.send(n).unwrap();
        Ok::<_, Infallible>((reads, got))
    });
    let passing = tokio::spawn(async move { pass_all(from, pin!(slow)).await });
    for taken in 1..=3 {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        assert_eq!(read.load(Ordering::SeqCst), taken);
        reads.add_permits(1);
        assert_eq!(gets.recv().await, Some(taken as i32 - 1));
    }
    reads.add_permits(2);
    assert_eq!(gets.recv().await, Some(3));
    assert_eq!(gets.recv().await, Some(4));
    assert!(matches!(passing.await.unwrap(), Passed::Closed(None)));
}

#[test]
fn messages_go_through_unchanged() {
    let input = r#"{"type":"input", "data":"é\r","beat":3,"typed":true,"later":[1]}"#;
    let beat = r#"{"type":"beat", "n":4}"#;
    let output = b"\x1b[0m\xff\x00".as_slice();
    assert_eq!(
        heard_from_browser(Ok(ws::Message::Text(input.into()))),
        Heard::Message(Message::text(input))
    );
    assert_eq!(
        heard_from_browser(Ok(ws::Message::Binary(output.into()))),
        Heard::Message(Message::binary(output))
    );
    assert_eq!(
        heard_from_remote(Ok(Message::text(beat))),
        Heard::Message(ws::Message::Text(beat.into()))
    );
    assert_eq!(
        heard_from_remote(Ok(Message::binary(output))),
        Heard::Message(ws::Message::Binary(output.into()))
    );
    let ping = || output.to_vec().into();
    assert_eq!(
        heard_from_browser(Ok(ws::Message::Ping(ping()))),
        Heard::Control
    );
    assert_eq!(heard_from_remote(Ok(Message::Ping(ping()))), Heard::Control);
}

#[tokio::test]
async fn what_is_said_while_it_opens_is_kept() {
    let mut early = Vec::new();
    let mut said = stream::iter([1, 2]).map(Heard::Message);
    let mut all = (&mut said).chain(stream::pending());
    let slow = async {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
    };
    let opened = unless_it_leaves(slow, &mut all, &mut early).await;
    assert_eq!((opened, early), (Some(()), vec![1, 2]));

    let mut leaving = stream::iter([Heard::Message(1), Heard::Closed(Some(1001))]);
    let opened = unless_it_leaves(pending::<()>(), &mut leaving, &mut Vec::new()).await;
    assert_eq!(opened, None);

    let mut early = Vec::new();
    let mut many = stream::repeat_with(|| Heard::Message(0));
    let slow = tokio::task::yield_now();
    unless_it_leaves(slow, &mut many, &mut early).await;
    assert!(early.len() <= MAX_EARLY, "{}", early.len());
}

#[tokio::test(start_paused = true)]
async fn a_socket_opened_during_a_take_over_shows_the_new_launch() {
    let h = harness(vec![row("m1", 1)]);
    let launches = h.machines.launches();
    launches.keep(&m1(), Kind::Terminal, "T1:old").await;
    let asked = Asked {
        machine: m1(),
        rest: "terminals/T1/socket".to_string(),
        path: "/api/terminals/T1/socket".to_string(),
    };
    let taking_over = launches.turn(&m1(), "T1").await;
    let mut shown = pin!(launch_after_a_take_over(&h.machines, &asked));
    let soon = Duration::from_secs(1);
    assert!(tokio::time::timeout(soon, &mut shown).await.is_err());
    launches.keep(&m1(), Kind::Terminal, "T1:new").await;
    drop(taking_over);
    assert_eq!(shown.await.unwrap().1, "new");
}

#[tokio::test]
async fn small_messages_are_sent_at_once() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let stream = connect_without_delay(&addr).await.unwrap();
    assert!(stream.nodelay().unwrap());
}
