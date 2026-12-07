//! The client against fake cores: plain TCP servers on free ports that answer what each test
//! needs (or nothing at all).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hub_client::{Client, ClientError, NOT_RESPONDING, NOT_RUNNING, Timeouts, VERSION_MISMATCH};

fn short() -> Timeouts {
    Timeouts {
        connect: Duration::from_secs(1),
        request: Duration::from_secs(1),
        scan: Duration::from_secs(1),
    }
}

fn write_core(dir: &Path, port: u16) {
    std::fs::write(
        dir.join("core.json"),
        format!(r#"{{"pid":1,"port":{port}}}"#),
    )
    .unwrap();
    std::fs::write(dir.join("token"), "tok\n").unwrap();
}

/// One request as the fake server saw it.
#[derive(Debug, Clone)]
struct Seen {
    head: String,
    body: String,
}

fn read_request(stream: &mut TcpStream) -> Option<Seen> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut head = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if line == "\r\n" {
            break;
        }
        head.push_str(&line);
    }
    let len = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0);
    let mut body = vec![0; len];
    reader.read_exact(&mut body).ok()?;
    Some(Seen {
        head,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

/// Answers each request with `answer(request line)` = (status, body); records what it saw.
fn fake_core(
    answer: impl Fn(&str) -> (u16, String) + Send + 'static,
) -> (u16, Arc<Mutex<Vec<Seen>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let Some(req) = read_request(&mut stream) else {
                continue;
            };
            let first = req.head.lines().next().unwrap_or("").to_string();
            log.lock().unwrap().push(req);
            let (status, body) = answer(&first);
            let resp = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    (port, seen)
}

fn state(api: u32) -> (u16, String) {
    (
        200,
        format!(r#"{{"api":{api},"passwordSet":true,"signedIn":false}}"#),
    )
}

fn connect(dir: &Path) -> Result<Client, ClientError> {
    Client::connect(dir, short())
}

#[test]
fn no_core_json_is_not_running() {
    let dir = tempfile::tempdir().unwrap();
    let err = connect(dir.path()).err().unwrap();
    assert!(matches!(err, ClientError::NotRunning));
    assert_eq!(
        err.to_string(),
        "core is not running; start it with alweice-hub serve"
    );
    assert_eq!(err.to_string(), NOT_RUNNING);
}

#[test]
fn a_closed_port_is_not_running() {
    let dir = tempfile::tempdir().unwrap();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    write_core(dir.path(), port);
    let err = connect(dir.path()).err().unwrap();
    assert!(matches!(err, ClientError::NotRunning), "{err:?}");
}

#[test]
fn a_missing_token_is_not_running_and_an_unreadable_one_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _) = fake_core(|_| state(1));
    write_core(dir.path(), port);
    let token = dir.path().join("token");
    std::fs::remove_file(&token).unwrap();
    assert!(matches!(
        connect(dir.path()).err().unwrap(),
        ClientError::NotRunning
    ));
    // A folder where the file should be cannot be read.
    std::fs::create_dir(&token).unwrap();
    let err = connect(dir.path()).err().unwrap();
    assert!(matches!(err, ClientError::ReadToken(..)), "{err:?}");
    assert!(
        err.to_string()
            .starts_with(&format!("Can't read {}: ", token.display())),
        "{err}"
    );
}

#[test]
fn a_core_that_never_answers_is_not_responding() {
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let held = Arc::new(Mutex::new(Vec::new()));
    let keep = held.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            keep.lock().unwrap().push(stream);
        }
    });
    write_core(dir.path(), port);
    let started = Instant::now();
    let err = connect(dir.path()).err().unwrap();
    assert!(matches!(err, ClientError::NotResponding), "{err:?}");
    assert_eq!(err.to_string(), NOT_RESPONDING);
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn another_api_version_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (port, seen) = fake_core(|_| state(2));
    write_core(dir.path(), port);
    let err = connect(dir.path()).err().unwrap();
    assert!(matches!(err, ClientError::VersionMismatch));
    assert_eq!(
        err.to_string(),
        "This CLI and the running core are different versions; use the same version."
    );
    assert_eq!(err.to_string(), VERSION_MISMATCH);
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[test]
fn requests_carry_the_token_and_json() {
    let dir = tempfile::tempdir().unwrap();
    let (port, seen) = fake_core(|line| {
        if line.starts_with("GET /api/auth/state") {
            state(1)
        } else if line.starts_with("DELETE") {
            (204, String::new())
        } else {
            (
                201,
                r#"{"id":"A","name":"n","kind":"k","kindName":"K","isDefaultDir":true,
                   "dirPath":"/d","status":"ok","hint":null}"#
                    .to_string(),
            )
        }
    });
    write_core(dir.path(), port);
    let client = connect(dir.path()).unwrap();
    let agent = client.add_agent("k", None, "n").unwrap();
    assert_eq!(agent.name, "n");
    client.remove_agent("A").unwrap();
    let seen = seen.lock().unwrap().clone();
    let post = &seen[1];
    assert!(post.head.starts_with("POST /api/agents "), "{}", post.head);
    let lower = post.head.to_lowercase();
    assert!(
        lower.contains("authorization: bearer tok\r\n"),
        "{}",
        post.head
    );
    assert!(lower.contains("content-type: application/json"));
    let body: serde_json::Value = serde_json::from_str(&post.body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({"kind": "k", "dir": null, "name": "n"})
    );
    let delete = &seen[2];
    assert!(delete.head.starts_with("DELETE /api/agents/A "));
    assert!(
        delete
            .head
            .to_lowercase()
            .contains("content-type: application/json")
    );
}

#[test]
fn the_core_s_error_message_is_passed_on() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _) = fake_core(|line| {
        if line.starts_with("GET /api/auth/state") {
            state(1)
        } else {
            (
                409,
                r#"{"error":{"code":"DUPLICATE_NAME","message":"An agent named \"x\" already exists."}}"#
                    .to_string(),
            )
        }
    });
    write_core(dir.path(), port);
    let client = connect(dir.path()).unwrap();
    let err = client.add_agent("k", None, "x").err().unwrap();
    match &err {
        ClientError::Api { status, code, .. } => {
            assert_eq!(*status, 409);
            assert_eq!(code, "DUPLICATE_NAME");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(err.to_string(), "An agent named \"x\" already exists.");
}
