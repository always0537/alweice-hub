use async_trait::async_trait;
use tokio::sync::watch;

use crate::machines::MachineId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    NeedsYou,
    Done,
    Failed,
}

impl NoticeKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            NoticeKind::NeedsYou => "needs_you",
            NoticeKind::Done => "done",
            NoticeKind::Failed => "failed",
        }
    }

    pub(crate) fn from_word(word: &str) -> Option<NoticeKind> {
        [NoticeKind::NeedsYou, NoticeKind::Done, NoticeKind::Failed]
            .into_iter()
            .find(|kind| kind.as_str() == word)
    }
}

#[derive(Debug)]
pub struct Notice {
    pub session: String,
    pub kind: NoticeKind,
    pub owner: Option<String>,
    pub own: bool,
    pub by_user: bool,
    pub again: bool,
    pub quota_until: Option<i64>,
}

#[async_trait]
pub trait SessionNotes: Send + Sync {
    async fn title_of(&self, id: &str) -> Result<Option<String>, String>;

    fn stopping(&self) -> watch::Receiver<bool>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionNotice {
    pub machine: Option<MachineId>,
    pub session: String,
    pub title: String,
    pub kind: NoticeKind,
    pub by_user: bool,
    pub again: bool,
    pub quota_until: Option<i64>,
    pub for_worker: bool,
}

#[async_trait]
pub trait NoticeGate: Send + Sync {
    async fn decide(&self, notice: SessionNotice) -> Option<SessionNotice>;
}
