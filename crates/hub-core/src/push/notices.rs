//! The notices of this core's sessions as the notifier takes them, and what it asks about those
//! sessions.

use async_trait::async_trait;
use tokio::sync::watch;

/// What a notice tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoticeKind {
    /// The session started waiting for an answer to a request.
    NeedsYou,
    /// A turn ended (or the agent replied between turns) and no result was waiting to be seen.
    Done,
    /// A turn ended with an error, or the CLI ended by itself with a reason.
    Failed,
}

impl NoticeKind {
    /// Its word in a push (PRD-25 I6) and in a `session.notice` event (DESIGN-34 I1).
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            NoticeKind::NeedsYou => "needs_you",
            NoticeKind::Done => "done",
            NoticeKind::Failed => "failed",
        }
    }

    /// The kind whose word is `word` ([`NoticeKind::as_str`]), if any.
    pub(crate) fn from_word(word: &str) -> Option<NoticeKind> {
        [NoticeKind::NeedsYou, NoticeKind::Done, NoticeKind::Failed]
            .into_iter()
            .find(|kind| kind.as_str() == word)
    }
}

/// A notice about one session of this core.
#[derive(Debug)]
pub(crate) struct Notice {
    pub session: String,
    pub kind: NoticeKind,
    /// `owner` in the session's view as it was then.
    pub owner: Option<String>,
    /// Whether the session was this Hub's own then.
    pub own: bool,
}

#[async_trait]
pub(crate) trait SessionNotes: Send + Sync {
    /// The title of session `id` now; `None` when it is not in the list. The error is for the log.
    async fn title_of(&self, id: &str) -> Result<Option<String>, String>;

    /// Turns true when the core stops, and closes when the sessions are gone.
    fn stopping(&self) -> watch::Receiver<bool>;
}
