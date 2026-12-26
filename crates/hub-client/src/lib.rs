//! Talking to the running core over its API, for the CLI. Finds the core through `core.json` and
//! signs requests with the `token` file, both in the data folder and read again for every
//! client.
//!
//! Only connection problems get messages of their own here (not running, not responding,
//! another version); errors the core answers with are passed on with the core's own `message`.

use std::fmt;
use std::io;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

pub mod install_lock;
pub mod release;
#[cfg(feature = "test-hooks")]
pub mod testing;
pub mod version;

/// The API version this client speaks; `GET /api/auth/state` must report the same.
pub const API_VERSION: u32 = 2;

pub const CORE_FILE: &str = "core.json";
pub const TOKEN_FILE: &str = "token";

pub const NOT_RUNNING: &str = "core is not running; start it with alweice-hub start";
pub const NOT_RESPONDING: &str = "core is not responding";
pub const VERSION_MISMATCH: &str =
    "This CLI and the running core are different versions; use the same version.";

/// How long to wait. Tests pass shorter ones.
#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    /// To connect.
    pub connect: Duration,
    /// For a whole request.
    pub request: Duration,
    /// For a whole scan, which runs every CLI's `--version`.
    pub scan: Duration,
    /// For removing an agent: the core ends its running sessions first, which may take a while
    /// (DESIGN-05 K120).
    pub remove: Duration,
}

impl Default for Timeouts {
    fn default() -> Timeouts {
        Timeouts {
            connect: Duration::from_secs(2),
            request: Duration::from_secs(10),
            scan: Duration::from_secs(20),
            remove: Duration::from_secs(60),
        }
    }
}

#[derive(Debug)]
pub enum ClientError {
    /// No `core.json` or `token`, or nothing listens on the port.
    NotRunning,
    /// Connected, but no answer in time.
    NotResponding,
    VersionMismatch,
    /// The token file exists but cannot be read.
    ReadToken(PathBuf, io::Error),
    /// The core refused the request; `message` is shown as is.
    Api {
        status: u16,
        code: String,
        message: String,
    },
    /// An answer that is not what the API sends.
    Unexpected(String),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClientError::NotRunning => f.write_str(NOT_RUNNING),
            ClientError::NotResponding => f.write_str(NOT_RESPONDING),
            ClientError::VersionMismatch => f.write_str(VERSION_MISMATCH),
            ClientError::ReadToken(path, e) => write!(f, "Can't read {}: {e}", path.display()),
            ClientError::Api { message, .. } => f.write_str(message),
            ClientError::Unexpected(what) => write!(f, "Unexpected answer from the core: {what}"),
        }
    }
}

impl std::error::Error for ClientError {}

/// What `core.json` says about the running core.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CoreFile {
    pub pid: u32,
    pub port: u16,
    /// The core process's creation time (ms since 1970); `None` in a `core.json` written by a
    /// core from before it was recorded.
    #[serde(rename = "startedAt", default)]
    pub started_at: Option<u64>,
    /// The id of the Hub install the core runs for; `None` when the core did not record it.
    #[serde(rename = "hubId", default)]
    pub hub_id: Option<String>,
    /// Whether the core ends when the session that started it ends; false when the core did
    /// not record it.
    #[serde(rename = "boundToSession", default)]
    pub bound_to_session: bool,
}

/// `core.json` in `data_dir`; `None` when it is missing or unreadable.
pub fn read_core_file(data_dir: &Path) -> Option<CoreFile> {
    std::fs::read(data_dir.join(CORE_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
}

/// `GET /api/hub`, which every core version answers the same way.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HubInfo {
    pub api: u32,
    pub version: String,
    pub pid: u32,
}

/// An answer: the body exactly as received, and parsed.
#[derive(Debug, Clone)]
pub struct Answer {
    pub body: String,
    pub json: Value,
}

/// An agent as `GET /api/agents` lists it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub kind_name: String,
    pub is_default_dir: bool,
    pub dir_path: String,
    pub status: String,
    pub hint: Option<String>,
}

/// A session as `GET /api/sessions` lists it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub agent_id: String,
    pub agent_name: String,
    pub kind_name: String,
    pub agent_session_id: String,
    pub cwd: String,
    pub title: String,
    pub updated_at: i64,
    /// `running`, `waiting` or `ended`; empty from a core that does not say.
    #[serde(default)]
    pub state: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundCli {
    pub kind: String,
    pub kind_name: String,
    pub path: String,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Candidate {
    pub kind: String,
    pub dir: Option<String>,
    pub label: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ScanResult {
    pub clis: Vec<FoundCli>,
    pub candidates: Vec<Candidate>,
}

/// What finds an agent by name: the name trimmed and case-folded, as the core compares names.
pub fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    Get,
    Post,
    Patch,
    Delete,
}

pub struct Client {
    base: String,
    token: String,
    timeouts: Timeouts,
}

fn classify(err: ureq::Error) -> ClientError {
    match err {
        ureq::Error::ConnectionFailed | ureq::Error::Timeout(ureq::Timeout::Connect) => {
            ClientError::NotRunning
        }
        ureq::Error::Io(e)
            if matches!(
                e.kind(),
                io::ErrorKind::ConnectionRefused | io::ErrorKind::AddrNotAvailable
            ) =>
        {
            ClientError::NotRunning
        }
        ureq::Error::Timeout(_) | ureq::Error::Io(_) => ClientError::NotResponding,
        other => ClientError::Unexpected(other.to_string()),
    }
}

impl Client {
    /// Reads `core.json` and `token` from `data_dir` and checks that the core speaks this
    /// client's API version.
    pub fn connect(data_dir: &Path, timeouts: Timeouts) -> Result<Client, ClientError> {
        let client = Self::connect_any_version(data_dir, timeouts)?;
        let state = client.auth_state()?;
        if state.json["api"].as_u64() != Some(u64::from(API_VERSION)) {
            return Err(ClientError::VersionMismatch);
        }
        Ok(client)
    }

    /// Reads `core.json` and `token` and checks that something listens on the port, without
    /// asking the core anything: for `GET /api/hub` and `POST /api/hub/stop`, which every core
    /// version answers, so `start`, `stop` and `status` work with a core of another version.
    pub fn connect_any_version(data_dir: &Path, timeouts: Timeouts) -> Result<Client, ClientError> {
        let core = read_core_file(data_dir).ok_or(ClientError::NotRunning)?;
        let token_path = data_dir.join(TOKEN_FILE);
        let token = match std::fs::read_to_string(&token_path) {
            Ok(t) => t.trim().to_string(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(ClientError::NotRunning),
            Err(e) => return Err(ClientError::ReadToken(token_path, e)),
        };
        // Whether anything listens decides "not running" (Windows retries a refused connection
        // to a closed port for about two seconds, which an HTTP timeout would report as "not
        // responding").
        let addr = SocketAddr::from(([127, 0, 0, 1], core.port));
        TcpStream::connect_timeout(&addr, timeouts.connect).map_err(|_| ClientError::NotRunning)?;
        Ok(Client {
            base: format!("http://127.0.0.1:{}", core.port),
            token,
            timeouts,
        })
    }

    /// `GET /api/auth/state`, whatever API version it reports.
    pub fn auth_state(&self) -> Result<Answer, ClientError> {
        self.send(Method::Get, "/api/auth/state", None, self.timeouts.request)
    }

    /// `GET /api/hub`.
    pub fn hub(&self) -> Result<HubInfo, ClientError> {
        let answer = self.send(Method::Get, "/api/hub", None, self.timeouts.request)?;
        Self::parse(&answer.json)
    }

    /// `POST /api/hub/stop`: asks the core to stop and returns once it has said yes (202); the
    /// core then exits on its own.
    pub fn stop(&self) -> Result<(), ClientError> {
        let body = json!({});
        self.send(
            Method::Post,
            "/api/hub/stop",
            Some(&body),
            self.timeouts.request,
        )
        .map(|_| ())
    }

    fn agent(&self, total: Duration) -> ureq::Agent {
        ureq::Agent::config_builder()
            .timeout_connect(Some(self.timeouts.connect))
            .timeout_global(Some(total))
            .http_status_as_error(false)
            .max_redirects(0)
            .proxy(None)
            .build()
            .into()
    }

    /// One request; non-GET requests carry `Content-Type: application/json` (the core requires
    /// it, also without a body).
    fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        total: Duration,
    ) -> Result<Answer, ClientError> {
        let agent = self.agent(total);
        let url = format!("{}{path}", self.base);
        let auth = format!("Bearer {}", self.token);
        let result = match method {
            Method::Get => agent.get(&url).header("Authorization", &auth).call(),
            Method::Delete => agent
                .delete(&url)
                .header("Authorization", &auth)
                .header("Content-Type", "application/json")
                .call(),
            Method::Post | Method::Patch => {
                let req = if method == Method::Post {
                    agent.post(&url)
                } else {
                    agent.patch(&url)
                };
                let text = body.map(Value::to_string).unwrap_or_default();
                req.header("Authorization", &auth)
                    .header("Content-Type", "application/json")
                    .send(text.as_bytes())
            }
        };
        let mut resp = result.map_err(classify)?;
        let status = resp.status().as_u16();
        let text = resp.body_mut().read_to_string().map_err(classify)?;
        let json: Value = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text)
                .map_err(|_| ClientError::Unexpected(format!("HTTP {status}")))?
        };
        if (200..300).contains(&status) {
            return Ok(Answer { body: text, json });
        }
        match (
            json["error"]["code"].as_str(),
            json["error"]["message"].as_str(),
        ) {
            (Some(code), Some(message)) => Err(ClientError::Api {
                status,
                code: code.to_string(),
                message: message.to_string(),
            }),
            _ => Err(ClientError::Unexpected(format!("HTTP {status}"))),
        }
    }

    fn parse<T: serde::de::DeserializeOwned>(value: &Value) -> Result<T, ClientError> {
        serde_json::from_value(value.clone()).map_err(|e| ClientError::Unexpected(e.to_string()))
    }

    /// `GET /api/agents`: the answer as sent, and its agents.
    pub fn list_agents(&self) -> Result<(Answer, Vec<Agent>), ClientError> {
        let answer = self.send(Method::Get, "/api/agents", None, self.timeouts.request)?;
        let agents = Self::parse(&answer.json["agents"])?;
        Ok((answer, agents))
    }

    /// `GET /api/agents/scan`, allowed more time than other requests.
    pub fn scan(&self) -> Result<(Answer, ScanResult), ClientError> {
        let answer = self.send(Method::Get, "/api/agents/scan", None, self.timeouts.scan)?;
        let result = Self::parse(&answer.json)?;
        Ok((answer, result))
    }

    /// `POST /api/agents`; `dir: None` is the kind's default folder.
    pub fn add_agent(
        &self,
        kind: &str,
        dir: Option<&str>,
        name: &str,
    ) -> Result<Agent, ClientError> {
        let body = json!({ "kind": kind, "dir": dir, "name": name });
        let answer = self.send(
            Method::Post,
            "/api/agents",
            Some(&body),
            self.timeouts.request,
        )?;
        Self::parse(&answer.json)
    }

    pub fn rename_agent(&self, id: &str, name: &str) -> Result<Agent, ClientError> {
        let body = json!({ "name": name });
        let path = format!("/api/agents/{id}");
        let answer = self.send(Method::Patch, &path, Some(&body), self.timeouts.request)?;
        Self::parse(&answer.json)
    }

    /// `GET /api/sessions`.
    pub fn list_sessions(&self) -> Result<Vec<Session>, ClientError> {
        let answer = self.send(Method::Get, "/api/sessions", None, self.timeouts.request)?;
        Self::parse(&answer.json["sessions"])
    }

    pub fn remove_agent(&self, id: &str) -> Result<(), ClientError> {
        let path = format!("/api/agents/{id}");
        self.send(Method::Delete, &path, None, self.timeouts.remove)
            .map(|_| ())
    }
}
