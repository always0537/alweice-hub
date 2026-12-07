//! Runs the built `alweice-hub` against temporary data folders. Never with the default folder or
//! port: every child gets `HUB_DATA_DIR` (or, with `HUB_TEST_HOME`, a temporary home).

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

pub fn exe() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_alweice-hub"));
    for name in [
        "HUB_DATA_DIR",
        "HUB_PORT",
        "HUB_WEB_DIR",
        "HUB_TEST_HOME",
        "HUB_TEST_PATH",
    ] {
        cmd.env_remove(name);
    }
    cmd
}

/// `alweice-hub <args>` with `HUB_DATA_DIR=<data>`.
pub fn hub(data: &Path, args: &[&str]) -> Command {
    let mut cmd = exe();
    cmd.env("HUB_DATA_DIR", data).args(args);
    cmd
}

/// `password set` with `input` on stdin (not a terminal).
pub fn password_set(data: &Path, input: &str) -> Output {
    let mut child = hub(data, &["password", "set"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

pub struct Core {
    pub child: Child,
    pub port: u16,
    pub first_lines: Vec<String>,
    lines: Receiver<String>,
}

pub const URL_PREFIX: &str = "Alweice Hub is running at http://127.0.0.1:";

impl Core {
    /// Starts `cmd` (a `serve`) and waits for the address line.
    pub fn start(mut cmd: Command) -> Core {
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (tx, rx) = channel();
        let stdout = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let first = match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(line) => line,
            Err(_) => {
                let _ = child.kill();
                let mut err = String::new();
                let _ = child.stderr.take().unwrap().read_to_string(&mut err);
                panic!("no address line; stderr: {err}");
            }
        };
        let port = first
            .strip_prefix(URL_PREFIX)
            .and_then(|rest| rest.strip_suffix('/'))
            .unwrap_or_else(|| panic!("unexpected first line: {first}"))
            .parse()
            .unwrap();
        let mut first_lines = vec![first];
        if let Ok(line) = rx.recv_timeout(Duration::from_millis(300)) {
            first_lines.push(line);
        }
        Core {
            child,
            port,
            first_lines,
            lines: rx,
        }
    }

    /// `serve --port 0 --web-dir <web>` on `data`.
    pub fn serve(data: &Path, web: &Path) -> Core {
        Core::start(hub(
            data,
            &["serve", "--port", "0", "--web-dir", web.to_str().unwrap()],
        ))
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Waits up to 20 s for the process to end.
    pub fn wait_exit(&mut self) -> Option<i32> {
        for _ in 0..200 {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code();
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("core did not exit");
    }

    /// What the core printed after the first lines, once it has exited.
    pub fn rest_of_stdout(&mut self) -> String {
        let mut out = String::new();
        while let Ok(line) = self.lines.recv_timeout(Duration::from_secs(5)) {
            out.push_str(&line);
            out.push('\n');
        }
        out
    }

    pub fn stderr(&mut self) -> String {
        let mut err = String::new();
        if let Some(mut e) = self.child.stderr.take() {
            let _ = e.read_to_string(&mut err);
        }
        err
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct Resp {
    pub status: u16,
    pub head: String,
    pub body: String,
}

impl Resp {
    /// Every value of header `name` (lower-case).
    pub fn headers(&self, name: &str) -> Vec<String> {
        self.head
            .lines()
            .filter_map(|l| l.split_once(':'))
            .filter(|(k, _)| k.trim().eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim().to_string())
            .collect()
    }

    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("{e}: {}", self.body))
    }
}

/// A raw HTTP/1.1 request with Host and `Connection: close`.
pub fn http(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Resp {
    let mut r =
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    for (k, v) in headers {
        r.push_str(&format!("{k}: {v}\r\n"));
    }
    if let Some(b) = body {
        r.push_str(&format!("Content-Length: {}\r\n", b.len()));
    }
    r.push_str("\r\n");
    if let Some(b) = body {
        r.push_str(b);
    }
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.write_all(r.as_bytes()).unwrap();
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    Resp {
        status,
        head: head.to_string(),
        body: body.to_string(),
    }
}

/// Every file under `dir`, recursively.
pub fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(files_under(&p));
        } else {
            out.push(p);
        }
    }
    out
}
