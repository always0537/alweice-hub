//! A minimal HTTP/1.1 client for the core's own port, shared by the probe and `stop_core`.
//!
//! It connects through `platform.net.connect_loopback`: on Windows a plain connect to a closed
//! loopback port takes about 2 s to be refused (measured 2.02-2.06 s), longer than the probe
//! timeout; `connect_loopback` answers in well under a millisecond. The connection is direct:
//! hyper's low-level client never reads HTTP_PROXY and the like, so a proxy the user configured
//! never sees these requests.

use std::io;
use std::time::Duration;

use http_body_util::{BodyExt, Empty};
use hub_platform::Platform;
use hyper::body::Bytes;
use hyper::client::conn::http1;
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use tokio::runtime::{Handle, RuntimeFlavor};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpError {
    /// Nobody listens on the port.
    Refused,
    /// No complete response within the timeout.
    Timeout,
    /// The connection was reset or closed before the response was complete.
    Reset,
    Other(String),
}

/// `connect_loopback` blocks; on a multi-thread runtime it runs without stalling other tasks.
fn connect(platform: &Platform, port: u16, timeout: Duration) -> io::Result<std::net::TcpStream> {
    let call = || platform.net.connect_loopback(port, timeout);
    let multi_thread = Handle::try_current()
        .is_ok_and(|h| matches!(h.runtime_flavor(), RuntimeFlavor::MultiThread));
    if multi_thread {
        tokio::task::block_in_place(call)
    } else {
        call()
    }
}

fn classify(e: hyper::Error) -> HttpError {
    if e.is_parse() || e.is_user() {
        HttpError::Other(e.to_string())
    } else {
        HttpError::Reset
    }
}

/// Aborts the connection task when the request is done or abandoned, so a peer that never
/// answers does not keep a task and a socket alive.
struct AbortOnDrop(tokio::task::AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn exchange(
    platform: &Platform,
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    timeout: Duration,
) -> Result<HttpResponse, HttpError> {
    let method =
        Method::from_bytes(method.as_bytes()).map_err(|e| HttpError::Other(e.to_string()))?;
    let stream = connect(platform, port, timeout).map_err(|e| match e.kind() {
        io::ErrorKind::ConnectionRefused => HttpError::Refused,
        io::ErrorKind::TimedOut => HttpError::Timeout,
        _ => HttpError::Other(e.to_string()),
    })?;
    stream
        .set_nonblocking(true)
        .map_err(|e| HttpError::Other(e.to_string()))?;
    let stream =
        tokio::net::TcpStream::from_std(stream).map_err(|e| HttpError::Other(e.to_string()))?;
    let (mut sender, conn) = http1::handshake::<_, Empty<Bytes>>(TokioIo::new(stream))
        .await
        .map_err(classify)?;
    let _conn = AbortOnDrop(tokio::spawn(conn).abort_handle());

    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(hyper::header::HOST, format!("127.0.0.1:{port}"));
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request = builder
        .body(Empty::new())
        .map_err(|e| HttpError::Other(e.to_string()))?;
    let response = sender.send_request(request).await.map_err(classify)?;
    let status = response.status().as_u16();
    let body = response
        .into_body()
        .collect()
        .await
        .map_err(classify)?
        .to_bytes()
        .to_vec();
    Ok(HttpResponse { status, body })
}

/// One request to `http://127.0.0.1:<port><path>` with `Host: 127.0.0.1:<port>` and no
/// `Origin`. `timeout` covers connecting, the response and the body.
pub async fn request(
    platform: &Platform,
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    timeout: Duration,
) -> Result<HttpResponse, HttpError> {
    tokio::time::timeout(
        timeout,
        exchange(platform, port, method, path, headers, timeout),
    )
    .await
    .unwrap_or(Err(HttpError::Timeout))
}
