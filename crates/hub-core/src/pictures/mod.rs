//! PRD-24's pictures: the `render_html` tool agents show an HTML file with, the copy it saves of
//! that file, the pages the web app shows a copy in, and the cleanup of old copies and drafts.

pub(crate) mod api;
mod check;
mod cleanup;
mod tool;

pub(crate) use cleanup::{cleanup_once, start_cleanup};
pub(crate) use tool::RenderHtml;

/// The folder under the data folder that holds each conversation's drafts folder.
pub(crate) const DRAFTS_DIR: &str = "drafts";

/// How long a picture is kept, in milliseconds (30 days).
const KEEP_MS: i64 = 30 * 86_400 * 1000;

/// The oldest `created_at` (unix milliseconds) a picture may have at `now` (unix seconds) and
/// still be there: exactly 30 days old is kept, a millisecond more is expired. The picture
/// routes and the cleanup all go by this.
pub(crate) fn oldest_kept(now: i64) -> i64 {
    now * 1000 - KEEP_MS
}

#[cfg(test)]
mod tests;
