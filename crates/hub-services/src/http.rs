//! Onread(response.map_err(|e| failure(e, proxied))?, self.id) HTTP request to a service or its sign-in server.
//!
//! Each runs on a thread of its own, not on the runtime's blocking ones: those are waited for when
//! the runtime ends, so a service that does not answer would keep the Hub from stopping.

use std::io::{self, Read};
use std::thread;
use std::time::Duration;

use hub_http::ureq::config::Config;
use hub_http::ureq::http::{Response, header};
use hub_http::ureq::{self, Body, RequestBuilder, Timeout};
use tokio::sync::oneshot;
use tokio::time::{Instant, timeout_at};

use crate::errors::Reason;
use crate::events::{Found, answer_in};

/// The longest connecting may take.
const CONNECT: Duration = Duration::from_secs(10);

/// The most bytes read of one answer.
const ANSWER_LIMIT: usize = 8 * 1024 * 1024;

/// By hand no `Debug`: the headers and the body hold secrets.
pub(crate) struct Request {
    url: String,
    headers: Vec<(&'static str, String)>,
    /// `None` is a `GET`.
    body: Option<Vec<u8>>,
    /// The JSON-RPC request an event stream may have the answer to.
    id: Option<u64>,
}

pub(crate) struct Answer {
    pub(crate) status: u16,
    /// Every `WWW-Authenticate`.
    pub(crate) challenges: Vec<String>,
    /// `Mcp-Session-Id`.
    pub(crate) session: Option<String>,
    /// Empty for a redirect, and when that of an error could not be read.
    pub(crate) body: Vec<u8>,
    /// There was more than is read of any answer.
    pub(crate) too_large: bool,
}

/// Why there is no answer.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Failure {
    pub(crate) reason: Reason,
    /// The service may have got the request.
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
            body: None,
            id: None,
        }
    }

    pub(crate) fn post(url: &str, content_type: &str, body: Vec<u8>) -> Request {
        let accept = "application/json, text/event-stream";
        Request {
            url: url.to_string(),
            headers: vec![
                ("Accept", accept.to_string()),
                ("Content-Type", content_type.to_string()),
            ],
            body: Some(body),
            id: None,
        }
    }

    pub(crate) fn header(mut self, name: &'static str, value: String) -> Request {
        self.headers.push((name, value));
        self
    }

    /// The answer may come in an event stream, as the message that answers `id`.
    pub(crate) fn answers(mut self, id: u64) -> Request {
        self.id = Some(id);
        self
    }

    /// Sends it and waits until `deadline`. Dropping the future only ends the waiting. No redirect
    /// is followed: it would take the secrets to an address nobody checked.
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
        let connect = left.min(CONNECT);
        let agent = hub_http::agent(&self.url, connect, left)
            .map_err(|_| Failure::before(Reason::Proxy))?;
        let proxied = Config::proxy(agent.config()).is_some();
        let response = match &self.body {
            None => self.prepare(agent.get(&self.url), connect).call(),
            Some(body) => self.prepare(agent.post(&self.url), connect).send(&body[..]),
        };
        read(response.map_err(|e| failure(e, proxied))?, self.id)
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

/// Only what surely happens before anything is sent counts as not sent.
fn failure(error: ureq::Error, proxied: bool) -> Failure {
    let unless_proxied = |reason| if proxied { Reason::Proxy } else { reason };
    match error {
        ureq::Error::HostNotFound => Failure::before(unless_proxied(Reason::HostNotFound)),
        ureq::Error::Io(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
            Failure::before(unless_proxied(Reason::Failed))
        }
        ureq::Error::Timeout(Timeout::Resolve | Timeout::Connect) => {
            Failure::before(Reason::Timeout)
        }
        ureq::Error::ConnectProxyFailed(_) | ureq::Error::InvalidProxyUrl => {
            Failure::before(Reason::Proxy)
        }
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => Failure::before(Reason::Tls),
        // How a failed handshake comes out of the connection.
        ureq::Error::Io(e) if e.kind() == io::ErrorKind::InvalidData => {
            Failure::before(Reason::Tls)
        }
        ureq::Error::Timeout(_) => Failure::after(Reason::Timeout),
        ureq::Error::Protocol(_) | ureq::Error::LargeResponseHeader(..) => {
            Failure::after(Reason::Garbled)
        }
        _ => Failure::after(Reason::Failed),
    }
}

fn read(mut response: Response<Body>, id: Option<u64>) -> Result<Answer, Failure> {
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
    let mut answer = Answer {
        status: status.as_u16(),
        challenges: challenges.map(str::to_string).collect(),
        session: header("mcp-session-id"),
        body: Vec::new(),
        too_large: false,
    };
    if status.is_redirection() {
        return Ok(answer);
    }
    let mut reader = response.body_mut().as_reader();
    let found = match id.filter(|_| stream) {
        Some(id) => answer_in(&mut reader, id, ANSWER_LIMIT),
        None => read_all(&mut reader, ANSWER_LIMIT),
    };
    match found {
        Ok(Found::Answer(body)) => answer.body = body,
        Ok(Found::TooLarge) => answer.too_large = true,
        Ok(Found::End) => return Err(Failure::after(Reason::Failed)),
        Err(e) if status.is_success() => {
            return Err(Failure::after(failure(ureq::Error::from(e), false).reason));
        }
        Err(_) => {}
    }
    Ok(answer)
}

/// Everything there is.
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
