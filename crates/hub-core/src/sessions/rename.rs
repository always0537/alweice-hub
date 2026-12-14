//! Renaming a session in the Hub (PRD-30): the name is normalized and checked, stored as the
//! user's name and sent as `session.updated`.

use unicode_segmentation::UnicodeSegmentation;

use super::{SessionError, SessionView, Sessions, db};

/// The longest name, in graphemes (what the user sees as one character).
pub(crate) const MAX_GRAPHEMES: usize = 200;

/// A name as the Hub keeps it: every line break (`\r\n` counts as one) and every other control
/// character becomes one space, then white space is trimmed from both ends.
pub(crate) fn normalize(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' && chars.peek() == Some(&'\n') {
            chars.next();
        }
        // U+2028 and U+2029 are line breaks without being control characters.
        if c.is_control() || c == '\u{2028}' || c == '\u{2029}' {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out.trim().to_string()
}

/// How many graphemes `name` has.
pub(crate) fn graphemes(name: &str) -> usize {
    name.graphemes(true).count()
}

impl Sessions {
    /// Renames session `id` to `name`, already normalized and checked: stored as the user's
    /// name at the time of now and sent as `session.updated` before this returns. A name equal
    /// to the stored title, normalized, changes nothing. Returns the session as it is now.
    pub async fn rename(&self, id: &str, name: &str) -> Result<SessionView, SessionError> {
        let (key, name, now) = (id.to_string(), name.to_string(), self.clock.now());
        let (row, written) = self
            .with_db(move |conn| db::rename(conn, &key, &name, now))
            .await?;
        let view = self.view(row).await?;
        if written {
            let data = serde_json::to_value(&view).unwrap_or_default();
            self.publish("session.updated", Some(&view.id), data);
        }
        Ok(view)
    }
}

#[cfg(test)]
pub(super) mod tests;
