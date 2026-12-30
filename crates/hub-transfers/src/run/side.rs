use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};

use async_trait::async_trait;
use axum::body::Bytes;
use futures_util::Stream;
use hub_base::error::ApiError;
use hub_files::transfer::source::{Hashed, PlanLine};
use hub_files::transfer::target::{Checked, FileId, Finish, Incoming, Part};
use hub_machines::machines::MachineId;
use hub_machines::machines::datalink::{LinkError, TransferError};
use tokio_util::sync::CancellationToken;

use crate::TransferId;
use crate::wait::Cancelled;

pub(crate) type ByteStream = Pin<Box<dyn Stream<Item = io::Result<Bytes>> + Send>>;

pub(crate) type PlanStream = Pin<Box<dyn Stream<Item = Result<PlanLine, SideError>> + Send>>;

pub(crate) struct ReadStream {
    pub size: u64,
    pub mtime: i64,
    pub body: ByteStream,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SideError {
    Item {
        code: String,
        message: String,
        length: Option<u64>,
    },
    Machine(LinkError),
    Interrupted(String),
}

impl SideError {
    pub(crate) fn item(code: &str, message: impl Into<String>) -> SideError {
        SideError::Item {
            code: code.to_string(),
            message: message.into(),
            length: None,
        }
    }

    pub(crate) fn code(&self) -> Option<&str> {
        match self {
            SideError::Item { code, .. } => Some(code),
            _ => None,
        }
    }

    pub(crate) fn offline() -> SideError {
        SideError::Machine(LinkError::MachineOffline)
    }
}

impl From<&ApiError> for SideError {
    fn from(e: &ApiError) -> SideError {
        SideError::item(e.code, e.message.clone())
    }
}

impl From<ApiError> for SideError {
    fn from(e: ApiError) -> SideError {
        SideError::from(&e)
    }
}

impl From<LinkError> for SideError {
    fn from(e: LinkError) -> SideError {
        SideError::Machine(e)
    }
}

impl From<TransferError> for SideError {
    fn from(e: TransferError) -> SideError {
        match e {
            TransferError::Unreachable(_) | TransferError::Offline => SideError::offline(),
            TransferError::Retry => SideError::Interrupted("sent again with a new token".into()),
        }
    }
}

pub(crate) const OFFSET_MISMATCH: &str = "OFFSET_MISMATCH";

#[async_trait]
pub(crate) trait Side: Send + Sync {
    async fn plan(&self, paths: &[PathBuf]) -> Result<PlanStream, SideError>;
    async fn read(&self, path: &Path, offset: u64) -> Result<ReadStream, SideError>;
    async fn hash(&self, path: &Path) -> Result<Hashed, SideError>;
    async fn trash(
        &self,
        top: &Path,
        rel: &str,
        entry: Option<&str>,
        forever: bool,
    ) -> Result<Option<String>, SideError>;
    async fn check(&self, dest: &Path, items: &[Incoming]) -> Result<Checked, SideError>;
    async fn part_length(&self, id: &FileId, dest: &Path) -> Result<u64, SideError>;
    async fn write(
        &self,
        id: &FileId,
        dest: &Path,
        offset: u64,
        len: u64,
        body: ByteStream,
    ) -> Result<(), SideError>;
    async fn finish(&self, f: &Finish) -> Result<PathBuf, SideError>;
    async fn put_small(&self, f: &Finish, body: Bytes) -> Result<PathBuf, SideError>;
    async fn discard(&self, parts: &[Part]) -> Result<(), SideError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BrokeOff {
    pub since: tokio::time::Instant,
}

#[async_trait]
pub(crate) trait Sides: Send + Sync {
    async fn side(&self, m: &MachineId) -> Result<Arc<dyn Side>, SideError>;
    async fn first_try_over(&self, _m: &MachineId) {}
    async fn wait(
        &self,
        t: &TransferId,
        m: &MachineId,
        cancel: &CancellationToken,
        broke: Option<BrokeOff>,
    ) -> Result<Arc<dyn Side>, Cancelled>;

    #[cfg(feature = "test-hooks")]
    fn replace_waiter_for_test(&self, _waiter: crate::wait::Waiter) {}
}

pub(crate) struct Watched {
    inner: ByteStream,
    broke: Arc<AtomicBool>,
}

impl Watched {
    pub(crate) fn new(inner: ByteStream) -> (Watched, Arc<AtomicBool>) {
        let broke = Arc::new(AtomicBool::new(false));
        (
            Watched {
                inner,
                broke: broke.clone(),
            },
            broke,
        )
    }
}

impl Stream for Watched {
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let next = self.inner.as_mut().poll_next(cx);
        if let Poll::Ready(Some(Err(_))) = &next {
            self.broke.store(true, Ordering::SeqCst);
        }
        next
    }
}

pub(crate) fn written(
    source_broke: bool,
    offset: u64,
    len: u64,
    after: u64,
) -> Result<(), SideError> {
    if source_broke {
        return Err(SideError::Interrupted("the file stopped coming".into()));
    }
    if after < offset.saturating_add(len) {
        return Err(SideError::Interrupted(format!(
            "the part is {after} bytes long, not {}",
            offset.saturating_add(len)
        )));
    }
    Ok(())
}
