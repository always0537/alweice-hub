//! One end of a transfer (I10): this machine, reached by calling the source and target
//! functions directly ([`super::local`]), or another one, reached over its data link
//! ([`super::remote`]). Both answer every failure as the same [`SideError`].

use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};

use async_trait::async_trait;
use axum::body::Bytes;
use futures_util::Stream;
use tokio_util::sync::CancellationToken;

use crate::error::ApiError;
use crate::files::transfer::source::{Hashed, PlanLine};
use crate::files::transfer::target::{Checked, FileId, Finish, Incoming, Part};
use crate::machines::MachineId;
use crate::machines::datalink::{LinkError, TransferError};
use crate::transfers::TransferId;
use crate::transfers::wait::Cancelled;

/// A file's bytes as they are read; an `Err` item means they stopped short.
pub(crate) type ByteStream = Pin<Box<dyn Stream<Item = io::Result<Bytes>> + Send>>;

/// The lines of a plan (I1) as they come.
pub(crate) type PlanStream = Pin<Box<dyn Stream<Item = Result<PlanLine, SideError>> + Send>>;

/// A file opened for reading (I2): its size and modification time then, and its bytes from the
/// offset asked for.
pub(crate) struct ReadStream {
    pub size: u64,
    pub mtime: i64,
    pub body: ByteStream,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SideError {
    /// This item's own trouble: recorded in its result, the transfer goes on.
    Item {
        code: String,
        message: String,
        /// The part's length, with `OFFSET_MISMATCH`.
        length: Option<u64>,
    },
    /// The machine cannot be used now: the transfer waits (I16).
    Machine(LinkError),
    /// The request or its body broke off: try again from where the target is.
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

    /// The code of an item's error; `None` for the other kinds.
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
            // Why the machine is gone is found out again while waiting.
            TransferError::Unreachable(_) | TransferError::Offline => SideError::offline(),
            TransferError::Retry => SideError::Interrupted("sent again with a new token".into()),
        }
    }
}

pub(crate) const OFFSET_MISMATCH: &str = "OFFSET_MISMATCH";

#[async_trait]
pub(crate) trait Side: Send + Sync {
    /// I1.
    // PRD39-S4b plans with it; until then only the tests do.
    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
    async fn plan(&self, paths: &[PathBuf]) -> Result<PlanStream, SideError>;
    /// I2.
    async fn read(&self, path: &Path, offset: u64) -> Result<ReadStream, SideError>;
    /// I3.
    async fn hash(&self, path: &Path) -> Result<Hashed, SideError>;
    /// I3b; `None` with `forever`.
    async fn trash(
        &self,
        top: &Path,
        rel: &str,
        entry: Option<&str>,
        forever: bool,
    ) -> Result<Option<String>, SideError>;
    /// I4.
    // PRD39-S4b checks the names with it before a transfer is queued.
    #[allow(dead_code)]
    async fn check(&self, dest: &Path, items: &[Incoming]) -> Result<Checked, SideError>;
    /// I5: the part's length.
    async fn part_length(&self, id: &FileId, dest: &Path) -> Result<u64, SideError>;
    /// I5: `len` bytes from `offset` on. A part that ends up shorter than `offset + len` broke
    /// off, as does `body` ending in an error.
    async fn write(
        &self,
        id: &FileId,
        dest: &Path,
        offset: u64,
        len: u64,
        body: ByteStream,
    ) -> Result<(), SideError>;
    /// I6.
    async fn finish(&self, f: &Finish) -> Result<PathBuf, SideError>;
    /// I6b.
    async fn put_small(&self, f: &Finish, body: Bytes) -> Result<PathBuf, SideError>;
    /// I7.
    async fn discard(&self, parts: &[Part]) -> Result<(), SideError>;
}

/// Detail 6: when this file first went waiting for breaking off; reset only when Y's length
/// grows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BrokeOff {
    pub since: tokio::time::Instant,
}

#[async_trait]
pub(crate) trait Sides: Send + Sync {
    /// Machine `m`'s side now: `local` always, another machine through its data link.
    async fn side(&self, m: &MachineId) -> Result<Arc<dyn Side>, SideError>;
    /// Waits until `m` can be used (I16) and gives its side; `Err` once `cancel` fires.
    /// `broke`: the wait is for a file that kept breaking off (detail 6), not for an error
    /// of the machine itself.
    async fn wait(
        &self,
        t: &TransferId,
        m: &MachineId,
        cancel: &CancellationToken,
        broke: Option<BrokeOff>,
    ) -> Result<Arc<dyn Side>, Cancelled>;

    /// The waits from now on go through `waiter` (a test's, with fake machines); sides that
    /// wait without one ignore it.
    #[cfg(feature = "test-hooks")]
    fn replace_waiter_for_test(&self, _waiter: crate::transfers::wait::Waiter) {}
}

/// A body sent on to a target that notes whether it ended in an error: the target then stopped
/// because the source did, whatever the target answers.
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

/// What a write's answer means once the part's length after it is known.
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
