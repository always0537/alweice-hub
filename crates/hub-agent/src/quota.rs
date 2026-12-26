//! The types of an account's quota, shared by every kind of agent (DESIGN-17).
//!
//! A share of a quota is always an integer in basis points: 1 bp = 0.01 %, 10000 = 100 %. An
//! integer keeps [`crate::session::SessionEvent`] `Eq` and leaves no floating-point error to
//! round the wrong way; a fraction is turned into basis points once, rounded to the nearest.
//!
//! Each kind reads its quota through its [`QuotaReader`] ([`crate::AgentKind::quota`]); errors
//! carry text passed through [`mask`].

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::AgentEnv;

#[cfg(test)]
mod tests;

/// One quota window of an account: how much of it is used, in basis points (1 bp = 0.01 %,
/// 10000 = 100 %, more than 10000 when over the limit), and when it resets (unix seconds,
/// `None` when unknown). JSON: `{"id":"5h","label":"5h","usedBp":1500,"resetsAt":1796979600}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindow {
    pub id: String,
    pub label: String,
    pub used_bp: u64,
    pub resets_at: Option<i64>,
}

/// An account's quota as read once: its groups of windows, in the order they are shown. Empty
/// when the account reported no window at all. JSON (camelCase):
/// `{"groups":[{"id":"main","label":null,"title":null,"windows":[...]}]}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quota {
    pub groups: Vec<QuotaGroup>,
    /// `None` when the agent does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<ExtraUsage>,
}

/// What an account may use beyond its plan, which costs money (PRD-58). JSON:
/// `{"available":true,"spendingUntil":null}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtraUsage {
    /// Work goes on, at a cost, once a window is full.
    pub available: bool,
    /// It is being used now: when the plan can be used again (unix seconds).
    #[serde(default)]
    pub spending_until: Option<i64>,
}

/// Windows that share a limit (for example a family of models). `label` is the short name shown
/// next to the windows, `title` the longer one shown on hover; both are `null` in JSON when the
/// kind has a single group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaGroup {
    pub id: String,
    pub label: Option<String>,
    pub title: Option<String>,
    pub windows: Vec<QuotaWindow>,
}

/// The id of the one group of a kind whose turns bring their own windows; the windows of a
/// turn are merged into this group.
pub const MAIN_GROUP: &str = "main";

/// How the id of a window that limits only one model begins, in [`MAIN_GROUP`].
pub const MODEL_WINDOW: &str = "model:";

/// The most characters an error message has ([`mask`] cuts longer ones).
pub const MESSAGE_CHARS: usize = 160;

/// Why reading a quota gave no [`Quota`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuotaError {
    /// The account is not signed in (or its sign-in was refused).
    NotSignedIn,
    /// Not readable now, but no error either: the quota comes again later on its own (for
    /// example once the CLI has renewed an expired sign-in).
    Stale,
    /// Reading failed. `message` is one line, already passed through [`mask`], at most
    /// [`MESSAGE_CHARS`] characters. `retry_after` is how many seconds the service asked to
    /// wait before the next read, when it said.
    Unavailable {
        message: String,
        retry_after: Option<u64>,
    },
}

impl QuotaError {
    /// [`QuotaError::Unavailable`] with `message` (already masked) and no `retry_after`.
    pub fn unavailable(message: impl Into<String>) -> QuotaError {
        QuotaError::Unavailable {
            message: message.into(),
            retry_after: None,
        }
    }
}

/// A boxed future that can be sent between threads.
pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// How one kind of agent reads an account's quota ([`crate::AgentKind::quota`]).
pub trait QuotaReader: Send + Sync {
    /// Reads the account's quota once. `dir` is the agent's folder (`None`: the kind's
    /// default); `probe_dir` is an empty folder a CLI may run in (made when missing).
    fn read<'a>(
        &'a self,
        env: &'a AgentEnv,
        dir: Option<&'a Path>,
        probe_dir: &'a Path,
    ) -> BoxFuture<'a, Result<Quota, QuotaError>>;
    /// Whether reading runs the kind's CLI (so a CLI not on PATH means no reading).
    fn needs_cli(&self) -> bool;
    /// Whether a turn brings no quota of its own, so the quota is read after each turn.
    fn reads_after_turn(&self) -> bool;
    /// The file whose change means the account was signed in again; `None` when a
    /// `NotSignedIn` does not stop the reading, also because there is no file to wait for now.
    fn sign_in_file(&self, home: &Path) -> Option<PathBuf>;
}

/// `text` made safe and short enough to show and log: terminal control sequences and control
/// characters removed, whitespace runs made one space, the user part of a URL and e-mail
/// addresses and long token-like strings replaced, cut to [`MESSAGE_CHARS`] characters with
/// `…`. Empty when nothing is left.
///
/// Written by hand without a regex crate: one function is not worth a crate.
pub fn mask(text: &str) -> String {
    let plain = strip_controls(text);
    let line = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = redact_userinfo(&line);
    let line = line
        .split(' ')
        .map(|word| if is_email(word) { "[email]" } else { word })
        .collect::<Vec<_>>()
        .join(" ");
    let line = redact_tokens(&line);
    truncate(&line)
}

const ESC: char = '\u{1b}';
const BEL: char = '\u{7}';

/// Step 1 of [`mask`]: ANSI escape sequences (CSI, OSC, DCS/SOS/PM/APC, two-character ones,
/// and an unfinished one at the end) and then control characters other than `\t`, `\n`, `\r`.
pub(crate) fn strip_controls(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c != ESC {
            if !is_dropped_control(c) {
                out.push(c);
            }
            i += 1;
            continue;
        }
        let Some(&next) = chars.get(i + 1) else {
            break;
        };
        i = match next {
            '[' => {
                let mut j = i + 2;
                while j < chars.len() && ('\u{30}'..='\u{3f}').contains(&chars[j]) {
                    j += 1;
                }
                while j < chars.len() && ('\u{20}'..='\u{2f}').contains(&chars[j]) {
                    j += 1;
                }
                if j < chars.len() && ('\u{40}'..='\u{7e}').contains(&chars[j]) {
                    j + 1
                } else if j >= chars.len() {
                    chars.len()
                } else {
                    // Not a CSI after all: only the escape goes, the rest stays.
                    i + 1
                }
            }
            ']' => {
                let mut j = i + 2;
                while j < chars.len() && chars[j] != BEL && chars[j] != ESC {
                    j += 1;
                }
                if j < chars.len() && chars[j] == BEL {
                    j + 1
                } else {
                    j
                }
            }
            'P' | 'X' | '^' | '_' => {
                let mut j = i + 2;
                while j < chars.len() && chars[j] != ESC {
                    j += 1;
                }
                j
            }
            '\u{40}'..='\u{5a}' | '\\' => i + 2,
            // Any other escape: the escape character goes, what follows stays.
            _ => i + 1,
        };
    }
    out
}

pub(crate) fn is_dropped_control(c: char) -> bool {
    (c <= '\u{1f}' && !matches!(c, '\t' | '\n' | '\r')) || ('\u{7f}'..='\u{9f}').contains(&c)
}

fn is_scheme_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')
}

/// Step 3 of [`mask`]: `<scheme>://<userinfo>@` becomes `<scheme>://[redacted]@`.
fn redact_userinfo(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i..].starts_with(&[':', '/', '/']) {
            let mut start = i;
            while start > 0 && is_scheme_char(chars[start - 1]) {
                start -= 1;
            }
            let has_scheme = start < i && chars[start].is_ascii_alphabetic();
            let mut end = i + 3;
            while end < chars.len() && !matches!(chars[end], '/' | '@' | '?' | '#' | ' ') {
                end += 1;
            }
            if has_scheme && end > i + 3 && chars.get(end) == Some(&'@') {
                out.push_str("://[redacted]@");
                i = end + 1;
                continue;
            }
            out.push_str("://");
            i += 3;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Step 4 of [`mask`]: one `@` with something on both sides, and a `.` inside the part after
/// it (not its first or last character).
pub(crate) fn is_email(word: &str) -> bool {
    let mut parts = word.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let domain: Vec<char> = domain.chars().collect();
    !local.is_empty() && domain.len() > 2 && domain[1..domain.len() - 1].contains(&'.')
}

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-')
}

/// Step 5 of [`mask`]: 32 or more `[A-Za-z0-9_-]` in a row become `[redacted]`.
fn redact_tokens(line: &str) -> String {
    const LONG: usize = 32;
    let mut out = String::with_capacity(line.len());
    let mut run = String::new();
    for c in line.chars().chain(std::iter::once(' ')) {
        if is_token_char(c) {
            run.push(c);
            continue;
        }
        if run.len() >= LONG {
            out.push_str("[redacted]");
        } else {
            out.push_str(&run);
        }
        run.clear();
        out.push(c);
    }
    out.pop();
    out
}

/// Step 6 of [`mask`]: longer than [`MESSAGE_CHARS`] characters becomes the first ones, without
/// trailing whitespace, and `…`.
fn truncate(line: &str) -> String {
    if line.chars().count() <= MESSAGE_CHARS {
        return line.to_string();
    }
    let head: String = line.chars().take(MESSAGE_CHARS - 1).collect();
    format!("{}…", head.trim_end())
}
