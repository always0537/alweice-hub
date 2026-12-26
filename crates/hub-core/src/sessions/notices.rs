//! The notices the sessions give whoever listens (the push notifier, PRD-25 I9): a session
//! needs you, is done or failed. Given where the mark is written, where it is known which mark
//! it is and what it replaced (ADR-25-4), not read back from the bus. Not stored: a restart of
//! the core gives none of the old ones again.

use tokio::sync::mpsc::UnboundedSender;

use super::Sessions;
use super::owner::OWN;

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

/// A notice about one session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Notice {
    pub session: String,
    pub kind: NoticeKind,
    /// `SessionView::owner` as it was then: by the time the notice is read another Hub may have
    /// taken the session over, or it has ended.
    pub owner: Option<String>,
}

impl Notice {
    /// Whether the session was this Hub's own.
    pub(crate) fn is_own(&self) -> bool {
        self.owner.as_deref() == Some(OWN)
    }
}

impl Sessions {
    /// Sends every notice to `notices` (the core sets it at the start; tests and the CLI leave
    /// it unset, and no notice is given). Call it before the sessions are shared.
    pub(crate) fn with_notices(mut self, notices: UnboundedSender<Notice>) -> Sessions {
        self.notices = Some(notices);
        self
    }

    /// Gives a notice about session `id`, without waiting for whoever listens. Nothing when
    /// no one listens, or no longer.
    pub(crate) fn notify(&self, id: &str, kind: NoticeKind) {
        if let Some(notices) = &self.notices {
            // The listener gone (the core stopping): nobody to tell.
            let _ = notices.send(Notice {
                session: id.to_string(),
                kind,
                owner: self.owner_label(id),
            });
        }
    }
}

#[cfg(test)]
mod tests;
