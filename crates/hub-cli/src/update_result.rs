use std::io;
use std::path::Path;

use serde_json::{Map, Value, json};

pub const FILE: &str = "update-result.json";

pub const UNREADABLE: &str = "Unreadable update result.";
pub const ENDED_WITHOUT_RESULT: &str = "The update ended without a result.";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum By {
    #[default]
    #[value(skip)]
    Command,
    Web,
    Hub,
}

impl By {
    pub fn word(self) -> Option<&'static str> {
        match self {
            By::Command => None,
            By::Web => Some("web"),
            By::Hub => Some("hub"),
        }
    }

    fn from_json(value: &Value) -> By {
        let word = value.get("by").and_then(Value::as_str);
        [By::Web, By::Hub]
            .into_iter()
            .find(|by| by.word() == word)
            .unwrap_or_default()
    }
}

const PREPARING: &str = "preparing";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateResult {
    Running {
        pid: u32,
        started_at: u64,
        preparing: bool,
    },
    Ready {
        to: String,
    },
    Done {
        from: Option<String>,
        to: String,
    },
    UpToDate {
        version: String,
    },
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
    Running {
        pid: u32,
        started_at: u64,
        preparing: bool,
    },
    Ended(UpdateResult),
}

impl Found {
    pub fn is_preparing(&self) -> bool {
        matches!(
            self,
            Found::Running {
                preparing: true,
                ..
            }
        )
    }

    pub fn tells_how_an_install_ended(&self) -> bool {
        matches!(self, Found::Ended(ended) if !matches!(ended, UpdateResult::Ready { .. }))
    }
}

impl UpdateResult {
    fn fields(&self) -> Vec<(&'static str, Value)> {
        let status = |s: &str| ("status", json!(s));
        match self {
            UpdateResult::Running {
                pid,
                started_at,
                preparing,
            } => {
                let mut fields = vec![
                    status("running"),
                    ("pid", json!(pid)),
                    ("startedAt", json!(started_at)),
                ];
                fields.extend(preparing.then(|| ("phase", json!(PREPARING))));
                fields
            }
            UpdateResult::Ready { to } => vec![status("ready"), ("to", json!(to))],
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

    pub fn to_line(&self, by: By) -> String {
        let fields: Vec<String> = self
            .fields()
            .into_iter()
            .chain(by.word().map(|by| ("by", json!(by))))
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
                preparing: o.get("phase").is_some_and(|phase| phase == PREPARING),
            },
            "ready" => UpdateResult::Ready { to: string("to")? },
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

pub fn write(path: &Path, by: By, result: &UpdateResult) -> io::Result<()> {
    let bytes = format!("{}\n", result.to_line(by));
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
    read_with_by(path).1
}

pub fn read_with_by(path: &Path) -> (By, Found) {
    let text = match std::fs::read(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (By::default(), Found::Missing),
        Err(_) => return (By::default(), Found::Unreadable),
    };
    let value = serde_json::from_slice::<Value>(&text).unwrap_or_default();
    let found = match UpdateResult::from_json(&value) {
        None => Found::Unreadable,
        Some(UpdateResult::Running {
            pid,
            started_at,
            preparing,
        }) => Found::Running {
            pid,
            started_at,
            preparing,
        },
        Some(ended) => Found::Ended(ended),
    };
    (By::from_json(&value), found)
}

pub fn judge(
    mut read: impl FnMut() -> Found,
    same_process: impl Fn(u32, u64) -> bool,
) -> Option<UpdateResult> {
    let seen = |found: Found| match found {
        Found::Missing => None,
        Found::Unreadable => Some(UpdateResult::Failed(Failed::plain(UNREADABLE))),
        Found::Running {
            pid,
            started_at,
            preparing,
        } => Some(UpdateResult::Running {
            pid,
            started_at,
            preparing,
        }),
        Found::Ended(ended) => Some(ended),
    };
    match read() {
        Found::Running {
            pid, started_at, ..
        } if !same_process(pid, started_at) => match read() {
            again @ Found::Running {
                pid, started_at, ..
            } if same_process(pid, started_at) => seen(again),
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
