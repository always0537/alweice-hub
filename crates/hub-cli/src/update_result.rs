//! `<data folder>/update-result.json`: how the last `update --result-file` (started by
//! `update --background`) went, for whoever started it to read later, possibly a core that was
//! not running yet when the update began. One JSON object per file, always replaced whole.
//!
//! It does not use the core's crate (AGENTS.md rule 9): the core turns what `read` returns into
//! its own types.

use std::io;
use std::path::Path;

use serde_json::{Map, Value, json};

/// The file's name in the data folder.
pub const FILE: &str = "update-result.json";

/// What the core takes a file for that is not one of the shapes `write` writes.
pub const UNREADABLE: &str = "Unreadable update result.";
/// What the core takes a `running` file for whose process is gone.
pub const ENDED_WITHOUT_RESULT: &str = "The update ended without a result.";

/// What one write puts in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateResult {
    /// The update process is at work: its pid and creation time (milliseconds, as
    /// `Platform::process_started_at` gives it), to tell whether it still is.
    Running {
        pid: u32,
        started_at: u64,
    },
    /// `from` is `None` when the version before is not known (`update --recover` found the swap
    /// finished).
    Done {
        from: Option<String>,
        to: String,
    },
    /// Already the latest release, or newer than it.
    UpToDate {
        version: String,
    },
    Failed(Failed),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    /// The step that failed; `None` for a failure before any step, or a refusal.
    pub step: Option<String>,
    /// The lines printed to stderr, joined with `\n`.
    pub message: String,
    pub log: Option<String>,
    /// The version installed after a rollback; `None` when nothing was swapped or the rollback
    /// failed.
    pub kept: Option<String>,
    pub rollback_failed: bool,
}

impl Failed {
    /// A failure with no step, no log and nothing swapped.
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

/// What `read` found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Missing,
    /// There, but not one of the shapes `write` writes.
    Unreadable,
    Running {
        pid: u32,
        started_at: u64,
    },
    /// `Done`, `UpToDate` or `Failed`; never `Running`.
    Ended(UpdateResult),
}

impl UpdateResult {
    /// The keys and values, in the order the file has them (`status` first, for whoever reads
    /// the file by eye).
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

    /// The JSON object on one line, without a line end.
    pub fn to_line(&self) -> String {
        let fields: Vec<String> = self
            .fields()
            .into_iter()
            .map(|(key, value)| format!("{}:{value}", Value::from(key)))
            .collect();
        format!("{{{}}}", fields.join(","))
    }

    /// One of the shapes `to_line` makes; `None` for anything else.
    pub fn from_json(value: &Value) -> Option<UpdateResult> {
        let o = value.as_object()?;
        let string = |key: &str| o.get(key)?.as_str().map(str::to_string);
        // A key that must be there, holding a string or null.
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

/// Replaces `path` with `result` through a temporary file next to it and a rename, so a reader
/// never sees half a file.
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

/// What `path` holds now.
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

/// How the update stands for the core, from `read` (the file read now) and `same_process`
/// (whether the pid and start time of a `running` file are a live process): `None` when there
/// is no file, `Running` only while its process runs. A `running` file whose process is gone is
/// read once more before it counts as ended without a result: the update may have written its
/// result just after the first read, and then ended.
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

/// Why `update --background` did not start an update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotStarted {
    /// Another install, uninstall or update holds the install lock: the line it printed.
    Busy(String),
    /// Anything else: what it printed.
    Other(String),
}

/// How `update --background` ended, from whether it succeeded and its stderr.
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
