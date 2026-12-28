//! The sockets that count as a browser for the quota service or not, as in `tests/common` of
//! hub-core.

use std::time::Duration;

use super::{Socket, TestCore, next, origin, sign_in, try_connect};

/// Connects to the event socket as a browser (with a new sign-in); its `hello` read.
pub fn browser(c: &TestCore) -> Socket {
    let cookie = sign_in(c);
    let origin = origin(c);
    let mut socket = try_connect(c, "since=0", &[("Cookie", &cookie), ("Origin", &origin)])
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

/// Closes the socket and waits a little for the core to count it gone.
pub fn close(mut socket: Socket) {
    let _ = socket.close(None);
    while socket.read().is_ok() {}
    std::thread::sleep(Duration::from_millis(300));
}
