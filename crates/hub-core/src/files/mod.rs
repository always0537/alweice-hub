//! `/api/files/*` (PRD-37): reading this machine's files for the web app's file panel.

pub(crate) mod list;

use std::time::{SystemTime, UNIX_EPOCH};

/// `time` as milliseconds since 1970; 0 when it is unknown or earlier.
pub(crate) fn millis(time: std::io::Result<SystemTime>) -> i64 {
    time.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
