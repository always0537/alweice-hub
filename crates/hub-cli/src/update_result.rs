use std::io;
use std::path::Path;

use serde_json::{Map, Value, json};

pub const FILE: &str = "update-result.json";

pub const UNREADABLE: &str = "Unreadable update result.";
pub const ENDED_WITHOUT_RESULT: &str = "The update ended without a result.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateResult {
    Running { pid: u32, started_at: u64 },
    Done { from: Option<String>, to: String },
    UpToDate { version: String },
    Failed(Failed),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    pub step: Option<String>,
    pub message: String,
    pub log: Option<String>,
    pub kept: Option<String>,
    pub rollback_failed: bool,
}

impl Failed {
    pub fn plain(message: impl Into<String>) -> Failed {
        Failed {
            step: None,
            message: message.into(),
            log: None,
            kept: None,
            rollback_failed: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Missing,
    Unreadable,
    Running { pid: u32, started_at: u64 },
    Ended(UpdateResult),
}

impl UpdateResult {
    fn fields(&self) -> Vec<(&'static str, Value)> {
        let status = |s: &str| ("status", json!(s));
        match self {
            UpdateResult::Running { pid, started_at } => vec![
                status("running"),
                ("pid", json!(pid)),
                ("startedAt", json!(started_at)),
            ],
            UpdateResult::Done { from, to } => {
                vec![status("done"), ("from", json!(from)), ("to", json!(to))]
            }
            UpdateResult::UpToDate { version } => {
                vec![status("up_to_date"), ("version", json!(version))]
            }
            UpdateResult::Failed(f) => vec![
                status("failed"),
                ("step", json!(f.step)),
                ("message", json!(f.message)),
                ("log", json!(f.log)),
                ("kept", json!(f.kept)),
                ("rollbackFailed", json!(f.rollback_failed)),
            ],
        }
    }

    pub fn to_line(&self) -> String {
        let fields: Vec<String> = self
            .fields()
            .into_iter()
            .map(|(key, value)| format!("{}:{value}", Value::from(key)))
            .collect();
        format!("{{{}}}", fields.join(","))
    }

    pub fn from_json(value: &Value) -> Option<UpdateResult> {
        let o = value.as_object()?;
        let string = |key: &str| o.get(key)?.as_str().map(str::to_string);
        let nullable = |o: &Map<String, Value>, key: &str| match o.get(key)? {
            Value::Null => Some(None),
            Value::String(s) => Some(Some(s.clone())),
            _ => None,
        };
        Some(match o.get("status")?.as_str()? {
            "running" => UpdateResult::Running {
                pid: u32::try_from(o.get("pid")?.as_u64()?).ok()?,
                started_at: o.get("startedAt")?.as_u64()?,
            },
            "done" => UpdateResult::Done {
                from: nullable(o, "from")?,
                to: string("to")?,
            },
            "up_to_date" => UpdateResult::UpToDate {
                version: string("version")?,
            },
            "failed" => UpdateResult::Failed(Failed {
                step: nullable(o, "step")?,
                message: string("message")?,
                log: nullable(o, "log")?,
                kept: nullable(o, "kept")?,
                rollback_failed: o.get("rollbackFailed")?.as_bool()?,
            }),
            _ => return None,
        })
    }
}

pub fn write(path: &Path, result: &UpdateResult) -> io::Result<()> {
    let bytes = format!("{}\n", result.to_line());
    let mut tmp_name = path
        .file_name()
        .ok_or_else(|| io::Error::other(format!("{}: not a file name", path.display())))?
        .to_os_string();
    tmp_name.push(format!(".{}.tmp", std::process::id()));
    let tmp = path.with_file_name(tmp_name);
    std::fs::write(&tmp, &bytes)?;
    crate::web::rename_retry(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

pub fn read(path: &Path) -> Found {
    let text = match std::fs::read(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Found::Missing,
        Err(_) => return Found::Unreadable,
    };
    let parsed = serde_json::from_slice::<Value>(&text)
        .ok()
        .and_then(|v| UpdateResult::from_json(&v));
    match parsed {
        None => Found::Unreadable,
        Some(UpdateResult::Running { pid, started_at }) => Found::Running { pid, started_at },
        Some(ended) => Found::Ended(ended),
    }
}

pub fn judge(
    mut read: impl FnMut() -> Found,
    same_process: impl Fn(u32, u64) -> bool,
) -> Option<UpdateResult> {
    let seen = |found: Found| match found {
        Found::Missing => None,
        Found::Unreadable => Some(UpdateResult::Failed(Failed::plain(UNREADABLE))),
        Found::Running { pid, started_at } => Some(UpdateResult::Running { pid, started_at }),
        Found::Ended(ended) => Some(ended),
    };
    match read() {
        Found::Running { pid, started_at } if !same_process(pid, started_at) => match read() {
            Found::Running { pid, started_at } if same_process(pid, started_at) => {
                Some(UpdateResult::Running { pid, started_at })
            }
            Found::Running { .. } => {
                Some(UpdateResult::Failed(Failed::plain(ENDED_WITHOUT_RESULT)))
            }
            again => seen(again),
        },
        found => seen(found),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotStarted {
    Busy(String),
    Other(String),
}

pub fn background_ended(success: bool, stderr: &str) -> Result<(), NotStarted> {
    if success {
        return Ok(());
    }
    let message = stderr.trim_end();
    if message == hub_client::install_lock::BUSY {
        Err(NotStarted::Busy(message.to_string()))
    } else {
        Err(NotStarted::Other(message.to_string()))
    }
}

#[cfg(test)]
mod tests;
