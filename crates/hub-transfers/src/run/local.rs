//! This machine as one end of a transfer: the source and target functions called directly
//! (ADR-39-2).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use async_trait::async_trait;
use axum::body::Bytes;
use hub_base::error::ApiError;
use hub_files::transfer::source::{self, Hashed};
use hub_files::transfer::target::{self, Checked, FileId, Finish, Incoming, Part};

use super::side::{
    ByteStream, OFFSET_MISMATCH, PlanStream, ReadStream, Side, SideError, Watched, written,
};
use crate::state::TransfersInner;

pub(crate) struct LocalSide {
    /// Weak: the engine lives in the state; once it cannot be had the core is stopping.
    state: Weak<TransfersInner>,
}

impl LocalSide {
    pub(crate) fn new(state: Weak<TransfersInner>) -> LocalSide {
        LocalSide { state }
    }

    fn state(&self) -> Result<Arc<TransfersInner>, SideError> {
        self.state.upgrade().ok_or_else(SideError::offline)
    }
}

/// A source or target function's error as the remote side would see it.
pub(crate) fn api_error(e: &ApiError) -> SideError {
    SideError::from(e)
}

#[async_trait]
impl Side for LocalSide {
    async fn plan(&self, paths: &[PathBuf]) -> Result<PlanStream, SideError> {
        let state = self.state()?;
        let lines = source::plan(&state.files, paths.to_vec());
        let stream = futures_util::stream::unfold(lines, |mut lines| async move {
            lines.recv().await.map(|line| (Ok(line), lines))
        });
        Ok(Box::pin(stream))
    }

    async fn read(&self, path: &Path, offset: u64) -> Result<ReadStream, SideError> {
        self.state()?;
        let reading = source::open_read(path, offset)
            .await
            .map_err(|e| api_error(&e))?;
        Ok(ReadStream {
            size: reading.size,
            mtime: reading.mtime,
            body: reading.body,
        })
    }

    async fn hash(&self, path: &Path) -> Result<Hashed, SideError> {
        self.state()?;
        source::hash(path).await.map_err(|e| api_error(&e))
    }

    async fn trash(
        &self,
        top: &Path,
        rel: &str,
        entry: Option<&str>,
        forever: bool,
    ) -> Result<Option<String>, SideError> {
        let state = self.state()?;
        source::trash(&state.files, top, rel, entry, forever)
            .await
            .map_err(|e| api_error(&e))
    }

    async fn check(&self, dest: &Path, items: &[Incoming]) -> Result<Checked, SideError> {
        let state = self.state()?;
        target::check(&state.files, dest, items)
            .await
            .map_err(|e| api_error(&e))
    }

    async fn part_length(&self, id: &FileId, dest: &Path) -> Result<u64, SideError> {
        let state = self.state()?;
        target::part_length(&state.files, id, dest)
            .await
            .map_err(|e| api_error(&e))
    }

    async fn write(
        &self,
        id: &FileId,
        dest: &Path,
        offset: u64,
        len: u64,
        body: ByteStream,
    ) -> Result<(), SideError> {
        let state = self.state()?;
        let (body, broke) = Watched::new(body);
        match target::write_part(&state.files, id, dest, offset, body).await {
            Ok(after) => written(
                broke.load(std::sync::atomic::Ordering::SeqCst),
                offset,
                len,
                after,
            ),
            // The function says the length only in its message; the route answers it beside
            // the error, so it is asked here to answer the same.
            Err(e) if e.code == OFFSET_MISMATCH => {
                let length = target::part_length(&state.files, id, dest)
                    .await
                    .map_err(|e| api_error(&e))?;
                Err(SideError::Item {
                    code: e.code.to_string(),
                    message: e.message,
                    length: Some(length),
                })
            }
            Err(e) => Err(api_error(&e)),
        }
    }

    async fn finish(&self, f: &Finish) -> Result<PathBuf, SideError> {
        let state = self.state()?;
        target::finish(&state.files, f)
            .await
            .map_err(|e| api_error(&e))
    }

    async fn put_small(&self, f: &Finish, body: Bytes) -> Result<PathBuf, SideError> {
        let state = self.state()?;
        let body = Box::pin(futures_util::stream::iter([Ok::<_, std::io::Error>(body)]));
        target::put_small(&state.files, f, body)
            .await
            .map_err(|e| api_error(&e))
    }

    async fn discard(&self, parts: &[Part]) -> Result<(), SideError> {
        let state = self.state()?;
        target::discard(&state.files, parts)
            .await
            .map_err(|e| api_error(&e))
    }
}
