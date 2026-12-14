//! The check every account e-mail passes before the usage panel shows it.

use crate::quota::{is_dropped_control, is_email};

/// Longest e-mail address the standards allow.
const MAX_EMAIL_CHARS: usize = 320;

#[cfg(test)]
mod tests;

/// `raw` trimmed, when it is safe to show as an e-mail; it shares the e-mail rule of the quota
/// error masking rather than having one of its own.
pub fn clean_email(raw: &str) -> Option<String> {
    let email = raw.trim();
    if email.chars().count() > MAX_EMAIL_CHARS {
        return None;
    }
    if email
        .chars()
        .any(|c| is_dropped_control(c) || matches!(c, '\t' | '\n' | '\r'))
    {
        return None;
    }
    is_email(email).then(|| email.to_string())
}
