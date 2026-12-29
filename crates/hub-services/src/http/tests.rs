use super::*;

fn io(kind: io::ErrorKind) -> ureq::Error {
    ureq::Error::Io(kind.into())
}

#[test]
fn only_what_surely_was_not_sent_counts_as_that() {
    for (error, reason) in [
        (ureq::Error::HostNotFound, Reason::HostNotFound),
        (io(io::ErrorKind::ConnectionRefused), Reason::Failed),
        (ureq::Error::Timeout(Timeout::Resolve), Reason::Timeout),
        (ureq::Error::Timeout(Timeout::Connect), Reason::Timeout),
        (ureq::Error::Tls("no"), Reason::Tls),
        (io(io::ErrorKind::InvalidData), Reason::Tls),
        (
            ureq::Error::ConnectProxyFailed("no".to_string()),
            Reason::Proxy,
        ),
    ] {
        assert_eq!(failure(error, false), Failure::before(reason));
    }
    for (error, reason) in [
        (io(io::ErrorKind::ConnectionReset), Reason::Failed),
        (io(io::ErrorKind::UnexpectedEof), Reason::Failed),
        (ureq::Error::Timeout(Timeout::Global), Reason::Timeout),
    ] {
        assert_eq!(failure(error, false), Failure::after(reason));
    }
}

/// Behind a proxy the Hub connects to nothing else.
#[test]
fn a_connection_that_fails_behind_a_proxy_is_the_proxys() {
    for error in [
        ureq::Error::HostNotFound,
        io(io::ErrorKind::ConnectionRefused),
    ] {
        assert_eq!(failure(error, true), Failure::before(Reason::Proxy));
    }
}

#[test]
fn no_more_than_the_limit_is_read() {
    assert!(matches!(read_all(&b"abc"[..], 3).unwrap(), Found::Answer(body) if body == b"abc"));
    assert!(matches!(
        read_all(io::repeat(b'a'), 3).unwrap(),
        Found::TooLarge
    ));
}
