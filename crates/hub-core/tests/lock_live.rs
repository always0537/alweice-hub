#![cfg(feature = "test-hooks")]

mod common;

use common::live::*;
use std::time::{Duration, Instant};

use common::{JSON, Resp, Socket, TestCore, read_message, sign_in};
use tokio_tungstenite::tungstenite::{self, Message};

fn with_cookie(c: &TestCore, method: &str, path: &str, cookie: &str) -> Resp {
    let headers: Vec<(&str, &str)> = if method == "GET" {
        vec![("Cookie", cookie)]
    } else {
        vec![("Cookie", cookie), JSON]
    };
    c.req(method, path, &headers, (method != "GET").then_some("{}"))
}

fn browser(c: &TestCore, cookie: &str) -> Socket {
    let origin = common::origin(c);
    let mut socket = common::try_connect(c, "since=0", &[("Cookie", cookie), ("Origin", &origin)])
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(common::next(&mut socket)["type"], "hello");
    socket
}

fn close_code(socket: &mut Socket) -> (u16, Duration) {
    let start = Instant::now();
    loop {
        match read_message(socket) {
            Ok(Message::Close(frame)) => {
                return (frame.map_or(0, |f| f.code.into()), start.elapsed());
            }
            Ok(_) => {}
            Err(e) => panic!("no close frame: {e}"),
        }
    }
}

fn stays_open(socket: &mut Socket, quiet: Duration) {
    let end = Instant::now() + quiet;
    while let Some(left) = end
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
    {
        socket.get_mut().set_read_timeout(Some(left)).unwrap();
        match read_message(socket) {
            Ok(Message::Ping(_) | Message::Pong(_)) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                break;
            }
            other => panic!("{other:?}"),
        }
    }
    socket
        .get_mut()
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
}

fn core_log(c: &TestCore) -> String {
    std::fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap_or_default()
}

fn slow_ping_core() -> TestCore {
    core_with(|c| c.events_ping = Some(Duration::from_secs(60)))
}

#[test]
fn lock_closes_the_socket_with_4423() {
    let c = slow_ping_core();
    let one = sign_in(&c);
    let two = sign_in(&c);
    let mut first = browser(&c, &one);
    let mut second = browser(&c, &two);
    let r = with_cookie(&c, "POST", "/api/lock", &one);
    assert_eq!(r.status, 204, "{}", r.body);
    let (code, took) = close_code(&mut first);
    assert_eq!(code, hub_core::events::LOCKED);
    assert!(took < Duration::from_secs(1), "{took:?}");
    assert!(core_log(&c).contains(hub_core::events::LOCKED_LOG));

    stays_open(&mut second, Duration::from_millis(500));
    with_cookie(&c, "POST", "/api/lock", &two);
    assert_eq!(close_code(&mut second).0, hub_core::events::LOCKED);
}
