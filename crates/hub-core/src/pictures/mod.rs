//! PRD-24's pictures: the `render_html` tool agents show an HTML file with, the copy it saves of
//! that file, the pages the web app shows a copy in, and the cleanup of old copies and drafts.

mod check;
mod tool;

pub(crate) use tool::RenderHtml;

/// The folder under the data folder that holds each conversation's drafts folder.
pub(crate) const DRAFTS_DIR: &str = "drafts";

#[cfg(test)]
mod tests;
