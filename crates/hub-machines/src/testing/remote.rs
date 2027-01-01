use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::Response;
use tokio::sync::Semaphore;

use super::MachinesCore;

#[derive(Debug, Clone)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub query: Option<String>,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Seen {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

pub struct Answer {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: String,
}

impl Answer {
    pub fn json(status: u16, body: &str) -> Answer {
        Answer {
            status,
            headers: vec![("content-type", "application/json".to_string())],
            body: body.to_string(),
        }
    }

    pub fn cut_off() -> Answer {
        Answer {
            status: 0,
            headers: Vec::new(),
            body: String::new(),
        }
    }
}

pub type Respond = Arc<dyn Fn(&Seen, usize) -> Answer + Send + Sync>;

pub struct FakeRemote {
    pub port: u16,
    pub token: String,
    seen: Arc<Mutex<Vec<Seen>>>,
    gate: Arc<Semaphore>,
}

impl FakeRemote {
    pub fn let_one_go(&self) {
        self.gate.add_permits(1);
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    pub fn seen_at(&self, path: &str) -> Vec<Seen> {
        self.seen().into_iter().filter(|s| s.path == path).collect()
    }
}

pub fn fake_remote<C: MachinesCore>(c: &C, respond: Respond) -> FakeRemote {
    fake_remote_holding(c, |_| false, respond)
}

pub fn fake_remote_holding<C: MachinesCore>(
    c: &C,
    held: fn(&Seen) -> bool,
    respond: Respond,
) -> FakeRemote {
    c.rt().block_on(serve_holding(held, respond))
}

pub async fn serve(respond: impl Fn(&Seen, usize) -> Answer + Send + Sync + 'static) -> FakeRemote {
    serve_holding(|_| false, Arc::new(respond)).await
}

pub async fn serve_holding(held: fn(&Seen) -> bool, respond: Respond) -> FakeRemote {
    let gate = Arc::new(Semaphore::new(0));
    let entry = gate.clone();
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let noted = seen.clone();
    let app = axum::Router::new().fallback(move |req: Request| {
        let noted = noted.clone();
        let respond = respond.clone();
        let gate = entry.clone();
        async move {
            let (parts, body) = req.into_parts();
            let body = axum::body::to_bytes(body, 1 << 20)
                .await
                .unwrap_or_default();
            let seen = Seen {
                method: parts.method.to_string(),
                path: parts.uri.path().to_string(),
                query: parts.uri.query().map(str::to_string),
                headers: parts
                    .headers
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
                    .collect(),
                body: String::from_utf8_lossy(&body).into_owned(),
            };
            let before = {
                let mut all = noted.lock().unwrap();
                let before = all.iter().filter(|s| s.path == seen.path).count();
                all.push(seen.clone());
                before
            };
            if held(&seen) {
                gate.acquire().await.unwrap().forget();
            }
            let answer = respond(&seen, before);
            if answer.status == 0 {
                // Unlike `panic!`, prints nothing.
                std::panic::resume_unwind(Box::new("cut off"));
            }
            let mut resp = Response::new(Body::from(answer.body));
            *resp.status_mut() = StatusCode::from_u16(answer.status).unwrap();
            for (k, v) in answer.headers {
                resp.headers_mut().append(
                    HeaderName::from_static(k),
                    HeaderValue::from_str(&v).unwrap(),
                );
            }
            resp
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    FakeRemote {
        port,
        token: "fake-remote-token".to_string(),
        seen,
        gate,
    }
}

pub fn ok_remote<C: MachinesCore>(c: &C) -> FakeRemote {
    fake_remote(c, Arc::new(|_, _| Answer::json(200, "{}")))
}
