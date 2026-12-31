use std::net::TcpListener;

use super::*;

fn io(kind: io::ErrorKind) -> ureq::Error {
    ureq::Error::Io(kind.into())
}

#[test]
fn only_what_surely_was_not_sent_counts_as_that() {
    let not_sent = |error| not_sent(error, false, || true);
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
        assert_eq!(not_sent(error), Failure::before(reason));
    }
    for (error, reason) in [
        (io(io::ErrorKind::ConnectionReset), Reason::Failed),
        (ureq::Error::Timeout(Timeout::Global), Reason::Timeout),
    ] {
        assert_eq!(not_sent(error), Failure::after(reason));
    }
}

#[test]
fn a_connection_that_fails_behind_a_proxy_is_the_proxys() {
    for error in [
        ureq::Error::HostNotFound,
        io(io::ErrorKind::ConnectionRefused),
        io(io::ErrorKind::Other),
    ] {
        let failure = not_sent(error, true, || false);
        assert_eq!(failure, Failure::before(Reason::Proxy));
    }
}

/// A broken TLS record looks the same during the handshake and after the request.
#[test]
fn a_secure_connection_that_breaks_later_says_nothing_of_the_request() {
    assert_eq!(lost(&io(io::ErrorKind::InvalidData)), Reason::Failed);
}

fn post(url: &str) -> Failure {
    let request = Request::post(url, "text/plain", b"abc".to_vec());
    request.run(Duration::from_secs(20)).err().unwrap()
}

/// No part of a name may have more than 63 characters.
#[test]
fn a_name_that_cannot_be_found_is_told() {
    let url = format!("https://{}.invalid/", "a".repeat(64));
    assert_eq!(post(&url), Failure::before(Reason::HostNotFound));
}

#[test]
fn a_request_is_sent_once_its_body_is_read() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"abc") {
            let mut part = [0; 1024];
            let read = stream.read(&mut part).unwrap();
            assert!(read > 0);
            request.extend_from_slice(&part[..read]);
        }
        String::from_utf8(request).unwrap()
    });
    let failure = post(&format!("http://127.0.0.1:{port}/"));
    assert_eq!(failure, Failure::after(Reason::Failed));
    let request = server.join().unwrap().to_ascii_lowercase();
    assert!(request.contains("content-length: 3\r\n"), "{request}");
    assert!(!request.contains("transfer-encoding"), "{request}");
}

#[test]
fn no_more_than_the_limit_is_read() {
    assert!(matches!(read_all(&b"abc"[..], 3).unwrap(), Found::Answer(body) if body == b"abc"));
    assert!(matches!(
        read_all(io::repeat(b'a'), 3).unwrap(),
        Found::TooLarge
    ));
}

struct NeverEnds;

impl Read for NeverEnds {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        loop {
            thread::park();
        }
    }
}

#[test]
fn an_error_in_a_stream_that_stays_open_goes_by_its_status() {
    for status in [401, 403, 404, 503] {
        let response = Response::builder()
            .status(status)
            .header("Content-Type", "text/event-stream")
            .body(Body::builder().reader(NeverEnds))
            .unwrap();
        let answer = read(response, Some(1), time::Instant::now()).unwrap();
        assert_eq!((answer.status, answer.body), (status, Vec::new()));
    }
}
