use hub_base::caller::OWN;
use tokio::sync::mpsc::UnboundedSender;

use super::Sessions;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    NeedsYou,
    Done,
    Failed,
}

impl NoticeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            NoticeKind::NeedsYou => "needs_you",
            NoticeKind::Done => "done",
            NoticeKind::Failed => "failed",
        }
    }

    pub fn from_word(word: &str) -> Option<NoticeKind> {
        [NoticeKind::NeedsYou, NoticeKind::Done, NoticeKind::Failed]
            .into_iter()
            .find(|kind| kind.as_str() == word)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub session: String,
    pub kind: NoticeKind,
    pub owner: Option<String>,
}

impl Notice {
    pub fn is_own(&self) -> bool {
        self.owner.as_deref() == Some(OWN)
    }
}

impl Sessions {
    pub(crate) fn with_notices(mut self, notices: UnboundedSender<Notice>) -> Sessions {
        self.notices = Some(notices);
        self
    }

    pub(crate) fn notify(&self, id: &str, kind: NoticeKind) {
        if let Some(notices) = &self.notices {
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
