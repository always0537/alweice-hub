pub(crate) mod api;
mod check;
mod cleanup;
mod tool;

pub(crate) use cleanup::{cleanup_once, start_cleanup};
pub(crate) use tool::RenderHtml;

pub(crate) const DRAFTS_DIR: &str = "drafts";

const KEEP_MS: i64 = 30 * 86_400 * 1000;

pub(crate) fn oldest_kept(now: i64) -> i64 {
    now * 1000 - KEEP_MS
}

#[cfg(test)]
mod tests;
