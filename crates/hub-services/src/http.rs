//! Each request runs on a thread of its own, not on the runtime's blocking ones: those are
//! waited for when the runtime ends, so a service that does not answer would keep the Hub from
//! stopping.

use std::io::{self, Read};
use std::net::ToSocketAddrs;
use std::sync::mpsc;
use std::thread;
use std::time::{self, Duration};

use hub_http::ureq::config::Config;
use hub_http::ureq::http::{Response, StatusCode, Uri, header};
use hub_http::ureq::typestate::WithBody;
use hub_http::ureq::{self, Body, RequestBuilder, SendBody, Timeout};
use tokio::sync::oneshot;
use tokio::time::{Instant, timeout_at};

use crate::errors::Reason;
use crate::events::{Found, answer_in};

const CONNECT: Duration = Duration::from_secs(10);

const ANSWER_LIMIT: usize = 8 * 1024 * 1024;

const EXPLANATION_WAIT: Duration = Duration::from_secs(2);

/// It has no `Debug`: the headers and the body hold secrets.
pub(crate) struct Request {
    url: String,
    headers: Vec<(&'static str, String)>,
    method: Method,
    id: Option<u64>,
}

enum Method {
    Get,
    Post(Vec<u8>),
    Delete(Vec<u8>),
}

impl Method {
    fn body(&self) -> &[u8] {
        match self {
            Method::Get => &[],
            Method::Post(body) | Method::Delete(body) => body,
        }
    }
}

pub(crate) struct Answer {
    pub(crate) status: u16,
    pub(crate) challenges: Vec<String>,
    pub(crate) session: Option<String>,
    pub(crate) body: Vec<u8>,
    pub(crate) too_large: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Failure {
    pub(crate) reason: Reason,
    pub(crate) sent: bool,
}

impl Failure {
    fn before(reason: Reason) -> Failure {
        let sent = false;
        Failure { reason, sent }
    }

    fn after(reason: Reason) -> Failure {
        let sent = true;
        Failure { reason, sent }
    }
}

impl Request {
    pub(crate) fn get(url: &str) -> Request {
        Request {
            url: url.to_string(),
            headers: vec![("Accept", "application/json".to_string())],
            method: Method::Get,
            id: None,
        }
    }

    pub(crate) fn post(url: &str, content_type: &str, body: Vec<u8>) -> Request {
        Request::with_body(url, content_type, Method::Post(body))
    }

    pub(crate) fn delete(url: &str, content_type: &str, body: Vec<u8>) -> Request {
        Request::with_body(url, content_type, Method::Delete(body))
    }

    fn with_body(url: &str, content_type: &str, method: Method) -> Request {
        let accept = "application/json, text/event-stream";
        Request {
            url: url.to_string(),
            headers: vec![
                ("Accept", accept.to_string()),
                ("Content-Type", content_type.to_string()),
            ],
            method,
            id: None,
        }
    }

    pub(crate) fn header(mut self, name: &'static str, value: String) -> Request {
        self.headers.push((name, value));
        self
    }

    pub(crate) fn answers(mut self, id: u64) -> Request {
        self.id = Some(id);
        self
    }

    /// No redirect is followed: it would take the secrets to an address nobody checked.
    pub(crate) async fn send(self, deadline: Instant) -> Result<Answer, Failure> {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Failure::before(Reason::Timeout));
        }
        let (done, answer) = oneshot::channel();
        let run = move || {
            let _ = done.send(self.run(left));
        };
        let thread = thread::Builder::new().name("service request".to_string());
        if thread.spawn(run).is_err() {
            return Err(Failure::before(Reason::Failed));
        }
        match timeout_at(deadline, answer).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) => Err(Failure::after(Reason::Failed)),
            Err(_) => Err(Failure::after(Reason::Timeout)),
        }
    }

    fn run(self, left: Duration) -> Result<Answer, Failure> {
        let started = time::Instant::now();
        let connect = left.min(CONNECT);
        let agent = hub_http::agent(&self.url, connect, left)
            .map_err(|_| Failure::before(Reason::Proxy))?;
        let proxy = Config::proxy(agent.config()).map(|p| format!("{}:{}", p.host(), p.port()));
        let mut body = Watched {
            body: self.method.body(),
            read: false,
        };
        let mut send = |request: RequestBuilder<WithBody>| {
            self.prepare(request, connect)
                // The body does not tell its length by itself.
                .header("Content-Length", self.method.body().len())
                .send(SendBody::from_reader(&mut body))
        };
        let response = match self.method {
            Method::Get => self.prepare(agent.get(&self.url), connect).call(),
            Method::Post(_) => send(agent.post(&self.url)),
            Method::Delete(_) => send(agent.delete(&self.url).force_send_body()),
        };
        let sent = body.read;
        let response = response.map_err(|e| {
            if sent {
                return Failure::after(lost(&e));
            }
            let address = proxy.clone().or_else(|| address(&self.url));
            let found = || address.is_some_and(|a| a.to_socket_addrs().is_ok());
            not_sent(e, proxy.is_some(), found)
        });
        read(response?, self.id, started + left)
    }

    fn prepare<B>(&self, mut request: RequestBuilder<B>, connect: Duration) -> RequestBuilder<B> {
        for (name, value) in &self.headers {
            request = request.header(*name, value);
        }
        request
            .config()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_resolve(Some(connect))
            .build()
    }
}

/// The connection is made, with TLS too, before the body is read, and a service can do nothing
/// with a request that lacks its body.
struct Watched<'a> {
    body: &'a [u8],
    read: bool,
}

impl Read for Watched<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.read = true;
        self.body.read(buf)
    }
}

fn address(url: &str) -> Option<String> {
    let uri: Uri = url.parse().ok()?;
    let usual = if uri.scheme_str() == Some("http") {
        80
    } else {
        443
    };
    let port = uri.port_u16().unwrap_or(usual);
    Some(format!("{}:{port}", uri.host()?))
}

/// `found` looks the name up: a lookup that fails looks like any other failure of the
/// connection.
fn not_sent(error: ureq::Error, proxied: bool, found: impl FnOnce() -> bool) -> Failure {
    let unless_proxied = |reason| if proxied { Reason::Proxy } else { reason };
    Failure::before(match error {
        ureq::Error::HostNotFound => unless_proxied(Reason::HostNotFound),
        ureq::Error::Io(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
            unless_proxied(Reason::Failed)
        }
        ureq::Error::Timeout(Timeout::Resolve | Timeout::Connect) => Reason::Timeout,
        ureq::Error::ConnectProxyFailed(_) | ureq::Error::InvalidProxyUrl => Reason::Proxy,
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => Reason::Tls,
        // How a failed handshake comes out of the connection.
        ureq::Error::Io(e) if e.kind() == io::ErrorKind::InvalidData => Reason::Tls,
        ureq::Error::Io(_) if !found() => unless_proxied(Reason::HostNotFound),
        e => return Failure::after(lost(&e)),
    })
}

fn lost(error: &ureq::Error) -> Reason {
    match error {
        ureq::Error::Timeout(_) => Reason::Timeout,
        ureq::Error::Protocol(_) | ureq::Error::LargeResponseHeader(..) => Reason::Garbled,
        _ => Reason::Failed,
    }
}

fn read(
    response: Response<Body>,
    id: Option<u64>,
    until: time::Instant,
) -> Result<Answer, Failure> {
    let status = response.status();
    let challenges = response.headers().get_all(header::WWW_AUTHENTICATE);
    let challenges = challenges.iter().filter_map(|v| v.to_str().ok());
    let header = |name: &str| {
        let value = response.headers().get(name)?;
        value.to_str().ok().map(str::to_string)
    };
    let content_type = header("content-type").unwrap_or_default();
    let stream = content_type
        .to_ascii_lowercase()
        .starts_with("text/event-stream");
    let asks_mcp = id.is_some();
    let mut answer = Answer {
        status: status.as_u16(),
        challenges: challenges.map(str::to_string).collect(),
        session: header("mcp-session-id"),
        body: Vec::new(),
        too_large: false,
    };
    let id = id.filter(|_| stream);
    if !status.is_success() {
        if status.is_client_error() && !(status == StatusCode::UNAUTHORIZED && asks_mcp) {
            let wait = until.saturating_duration_since(time::Instant::now()) / 2;
            answer.body = explanation(response.into_body(), id, wait.min(EXPLANATION_WAIT));
        }
        return Ok(answer);
    }
    match find(response.into_body().into_reader(), id) {
        Ok(Found::Answer(body)) => answer.body = body,
        Ok(Found::TooLarge) => answer.too_large = true,
        Ok(Found::End) => return Err(Failure::after(Reason::Failed)),
        Err(e) => return Err(Failure::after(lost(&ureq::Error::from(e)))),
    }
    Ok(answer)
}

fn find(reader: impl Read, id: Option<u64>) -> io::Result<Found> {
    match id {
        Some(id) => answer_in(reader, id, ANSWER_LIMIT),
        None => read_all(reader, ANSWER_LIMIT),
    }
}

/// An event stream may never end.
fn explanation(body: Body, id: Option<u64>, wait: Duration) -> Vec<u8> {
    let (done, found) = mpsc::channel();
    let read = move || {
        let _ = done.send(find(body.into_reader(), id));
    };
    let thread = thread::Builder::new().name("service error".to_string());
    if thread.spawn(read).is_err() {
        return Vec::new();
    }
    match found.recv_timeout(wait) {
        Ok(Ok(Found::Answer(body))) => body,
        _ => Vec::new(),
    }
}

fn read_all(reader: impl Read, limit: usize) -> io::Result<Found> {
    let mut body = Vec::new();
    reader.take(limit as u64 + 1).read_to_end(&mut body)?;
    Ok(if body.len() <= limit {
        Found::Answer(body)
    } else {
        Found::TooLarge
    })
}

#[cfg(test)]
mod tests;
