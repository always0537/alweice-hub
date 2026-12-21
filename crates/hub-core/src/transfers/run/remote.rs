//! Another machine as one end of a transfer: its `/api/files/transfer/*` routes over its data
//! link (I9). Every answer is read into the same [`SideError`] the local side gives.

use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::task::{Context, Poll};

use async_trait::async_trait;
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Method, header};
use axum::response::Response;
use futures_util::{Stream, StreamExt};
use serde_json::{Value, json};

use super::side::{
    ByteStream, OFFSET_MISMATCH, PlanStream, ReadStream, Side, SideError, Watched, written,
};
use crate::files::download::encode_name;
use crate::files::list::Kind;
use crate::files::manage::conflicts::Conflict;
use crate::files::manage::errors::{ItemCode, ItemError};
use crate::files::transfer::source::{Hashed, PlanItem, PlanLine, Top};
use crate::files::transfer::target::{
    Checked, CheckedItem, FileId, Finish, Incoming, OnConflict, Part,
};
use crate::files::transfer::{
    CHECK_PATH, DISCARD_PATH, FILE_PATH, FINISH_PATH, HASH_PATH, PART_PATH, PLAN_PATH, READ_PATH,
    TRASH_PATH, TransferKind,
};
use crate::machines::datalink::TransferClient;

/// The most a JSON answer may be; a check of thousands of items stays well under it.
const JSON_LIMIT: usize = 16 * 1024 * 1024;
/// The most parts one discard may name, and the most bytes its body may have (I7).
const DISCARD_PARTS: usize = 1000;
const DISCARD_BYTES: usize = 48 * 1024;

pub(crate) struct RemoteSide {
    client: TransferClient,
}

impl RemoteSide {
    pub(crate) fn new(client: TransferClient) -> RemoteSide {
        RemoteSide { client }
    }

    async fn post(&self, path: &str, body: &Value) -> Result<Value, SideError> {
        let resp = self.client.send(Method::POST, path, Some(body)).await?;
        json_of(resp).await
    }

    async fn get(&self, path: &str) -> Result<Value, SideError> {
        let resp = self.client.send(Method::GET, path, None).await?;
        json_of(resp).await
    }
}

fn path_param(path: &Path) -> String {
    encode_name(&path.to_string_lossy())
}

/// What a non-2xx answer means: its `{"error": {"code", "message"}}`, with the part's `length`
/// beside an `OFFSET_MISMATCH`; anything else is `FAILED` with the status.
pub(crate) fn answer_error(status: u16, body: &[u8]) -> SideError {
    let parsed: Option<Value> = serde_json::from_slice(body).ok();
    let error = parsed.as_ref().and_then(|v| v.get("error"));
    match error.and_then(|e| e.get("code")).and_then(Value::as_str) {
        Some(code) => SideError::Item {
            code: code.to_string(),
            message: error
                .and_then(|e| e.get("message"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            length: (code == OFFSET_MISMATCH)
                .then(|| parsed.as_ref()?.get("length")?.as_u64())
                .flatten(),
        },
        None => SideError::item("FAILED", status.to_string()),
    }
}

/// A non-2xx answer's error; a body that breaks off while it is read broke off.
async fn error_of(resp: Response) -> SideError {
    let status = resp.status().as_u16();
    match axum::body::to_bytes(resp.into_body(), JSON_LIMIT).await {
        Ok(body) => answer_error(status, &body),
        Err(e) => SideError::Interrupted(e.to_string()),
    }
}

async fn json_of(resp: Response) -> Result<Value, SideError> {
    if !resp.status().is_success() {
        return Err(error_of(resp).await);
    }
    let body = axum::body::to_bytes(resp.into_body(), JSON_LIMIT)
        .await
        .map_err(|e| SideError::Interrupted(e.to_string()))?;
    serde_json::from_slice(&body).map_err(|_| bad_answer())
}

fn bad_answer() -> SideError {
    SideError::item("FAILED", "The machine gave an answer this Hub cannot read.")
}

fn header_number<T: std::str::FromStr>(headers: &HeaderMap, name: &str) -> Option<T> {
    headers.get(name)?.to_str().ok()?.parse().ok()
}

/// A body that must be `expected` bytes long: it ends in an error when it stops short, or when
/// reading it fails.
pub(crate) struct Counted<S> {
    inner: S,
    expected: u64,
    seen: u64,
    done: bool,
}

impl<S> Counted<S> {
    pub(crate) fn new(inner: S, expected: u64) -> Counted<S> {
        Counted {
            inner,
            expected,
            seen: 0,
            done: false,
        }
    }
}

impl<S, E> Stream for Counted<S>
where
    S: Stream<Item = Result<Bytes, E>> + Unpin,
    E: std::fmt::Display,
{
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.done {
            return Poll::Ready(None);
        }
        match self.inner.poll_next_unpin(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Some(Ok(chunk))) => {
                self.seen += chunk.len() as u64;
                Poll::Ready(Some(Ok(chunk)))
            }
            Poll::Ready(Some(Err(e))) => {
                self.done = true;
                Poll::Ready(Some(Err(io::Error::other(e.to_string()))))
            }
            Poll::Ready(None) => {
                self.done = true;
                if self.seen < self.expected {
                    let (seen, expected) = (self.seen, self.expected);
                    return Poll::Ready(Some(Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        format!("{seen} of {expected} bytes came"),
                    ))));
                }
                Poll::Ready(None)
            }
        }
    }
}

fn item_code(code: &str) -> ItemCode {
    match code {
        "ITEM_GONE" => ItemCode::ItemGone,
        "IN_USE" => ItemCode::InUse,
        "PERMISSION_DENIED" => ItemCode::PermissionDenied,
        "DISK_FULL" => ItemCode::DiskFull,
        "PATH_LOCKED" => ItemCode::PathLocked,
        "NO_TRASH" => ItemCode::NoTrash,
        "SKIPPED_NEW_CONFLICT" => ItemCode::SkippedNewConflict,
        "CHANGED" => ItemCode::Changed,
        "LINK_UNSUPPORTED" => ItemCode::LinkUnsupported,
        _ => ItemCode::Failed,
    }
}

fn item_error(v: Option<&Value>) -> Option<ItemError> {
    let v = v.filter(|v| !v.is_null())?;
    Some(ItemError::new(
        item_code(v.get("code").and_then(Value::as_str).unwrap_or_default()),
        v.get("message").and_then(Value::as_str).unwrap_or_default(),
    ))
}

fn kind_of(v: Option<&Value>) -> Option<TransferKind> {
    serde_json::from_value(v?.clone()).ok()
}

fn string_of(v: &Value, key: &str) -> Option<String> {
    v.get(key)?.as_str().map(str::to_string)
}

/// One line of I1 as the source sends it.
pub(crate) fn plan_line(v: &Value) -> Option<PlanLine> {
    if let Some(tops) = v.get("top").and_then(Value::as_array) {
        let tops = tops
            .iter()
            .map(|t| {
                Some(Top {
                    path: string_of(t, "path")?,
                    name: string_of(t, "name")?,
                    kind: kind_of(t.get("kind")),
                    trash: t.get("trash").and_then(Value::as_bool),
                    error: item_error(t.get("error")),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        return Some(PlanLine::Tops(tops));
    }
    if v.get("end").and_then(Value::as_bool) == Some(true) {
        return Some(PlanLine::End {
            files: v.get("files")?.as_u64()?,
            bytes: v.get("bytes")?.as_u64()?,
        });
    }
    let mode = match v.get("mode") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(m) => Some(Some(u32::try_from(m.as_u64()?).ok()?)),
    };
    Some(PlanLine::Item(PlanItem {
        top: usize::try_from(v.get("top")?.as_u64()?).ok()?,
        rel: string_of(v, "rel")?,
        kind: kind_of(v.get("kind")),
        size: v.get("size").and_then(Value::as_u64),
        mtime: v.get("mtime").and_then(Value::as_i64),
        mode,
        target: string_of(v, "target"),
        error: item_error(v.get("error")),
    }))
}

/// The lines of an NDJSON body, each read into a [`PlanLine`].
fn plan_lines(body: Body) -> PlanStream {
    struct Lines {
        body: axum::body::BodyDataStream,
        buf: Vec<u8>,
        ended: bool,
    }
    let start = Lines {
        body: body.into_data_stream(),
        buf: Vec::new(),
        ended: false,
    };
    let stream = futures_util::stream::unfold(start, |mut st| async move {
        loop {
            if let Some(at) = st.buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = st.buf.drain(..=at).collect();
                let parsed = serde_json::from_slice::<Value>(&line[..at])
                    .ok()
                    .and_then(|v| plan_line(&v))
                    .ok_or_else(bad_answer);
                if parsed.is_err() {
                    st.ended = true;
                }
                return Some((parsed, st));
            }
            if st.ended {
                return None;
            }
            match st.body.next().await {
                Some(Ok(chunk)) => st.buf.extend_from_slice(&chunk),
                Some(Err(e)) => {
                    st.ended = true;
                    return Some((Err(SideError::Interrupted(e.to_string())), st));
                }
                None => {
                    st.ended = true;
                    if !st.buf.is_empty() {
                        st.buf.clear();
                        return Some((
                            Err(SideError::Interrupted("a line was cut off".into())),
                            st,
                        ));
                    }
                }
            }
        }
    });
    Box::pin(stream)
}

fn kind_name(kind: TransferKind) -> Value {
    serde_json::to_value(kind).unwrap_or(Value::Null)
}

fn conflict_name(c: OnConflict) -> &'static str {
    match c {
        OnConflict::Replace => "replace",
        OnConflict::Keep => "keep",
        OnConflict::Fail => "fail",
    }
}

// For `check`, which PRD39-S4b uses.
#[allow(dead_code)]
fn list_kind(v: Option<&Value>) -> Option<Kind> {
    match v?.as_str()? {
        "dir" => Some(Kind::Dir),
        "file" => Some(Kind::File),
        _ => None,
    }
}

#[allow(dead_code)]
fn checked_of(v: &Value) -> Option<Checked> {
    let items = v
        .get("items")?
        .as_array()?
        .iter()
        .map(|i| {
            Some(CheckedItem {
                rel: string_of(i, "rel")?,
                target: string_of(i, "target")?,
                renamed: i.get("renamed")?.as_bool()?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let conflicts = v
        .get("conflicts")?
        .as_array()?
        .iter()
        .map(|c| {
            Some(Conflict {
                rel: string_of(c, "rel")?,
                existing: list_kind(c.get("existing"))?,
                incoming: list_kind(c.get("incoming"))?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Checked { items, conflicts })
}

fn path_of(v: &Value) -> Result<PathBuf, SideError> {
    string_of(v, "path")
        .map(PathBuf::from)
        .ok_or_else(bad_answer)
}

/// The parts in batches a discard takes: at most [`DISCARD_PARTS`] each, and a body of at most
/// [`DISCARD_BYTES`].
pub(super) fn discard_batches(parts: &[Part]) -> Vec<Value> {
    let mut batches = Vec::new();
    let mut batch: Vec<Value> = Vec::new();
    let mut size = 0;
    for p in parts {
        let one = json!({"id": p.id.as_str(), "dest": p.dest.to_string_lossy()});
        let len = one.to_string().len() + 1;
        if !batch.is_empty() && (batch.len() == DISCARD_PARTS || size + len > DISCARD_BYTES - 64) {
            batches.push(json!({ "parts": std::mem::take(&mut batch) }));
            size = 0;
        }
        size += len;
        batch.push(one);
    }
    if !batch.is_empty() {
        batches.push(json!({ "parts": batch }));
    }
    batches
}

#[async_trait]
impl Side for RemoteSide {
    async fn plan(&self, paths: &[PathBuf]) -> Result<PlanStream, SideError> {
        let paths: Vec<String> = paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let resp = self
            .client
            .send(Method::POST, PLAN_PATH, Some(&json!({ "paths": paths })))
            .await?;
        if !resp.status().is_success() {
            return Err(error_of(resp).await);
        }
        Ok(plan_lines(resp.into_body()))
    }

    async fn read(&self, path: &Path, offset: u64) -> Result<ReadStream, SideError> {
        let query = format!("{READ_PATH}?path={}&offset={offset}", path_param(path));
        let resp = self.client.send(Method::GET, &query, None).await?;
        if !resp.status().is_success() {
            return Err(error_of(resp).await);
        }
        let headers = resp.headers();
        let (Some(size), Some(mtime), Some(len)) = (
            header_number::<u64>(headers, "x-alweice-size"),
            header_number::<i64>(headers, "x-alweice-mtime"),
            header_number::<u64>(headers, header::CONTENT_LENGTH.as_str()),
        ) else {
            return Err(bad_answer());
        };
        let body = Counted::new(resp.into_body().into_data_stream(), len);
        Ok(ReadStream {
            size,
            mtime,
            body: Box::pin(body),
        })
    }

    async fn hash(&self, path: &Path) -> Result<Hashed, SideError> {
        let v = self
            .post(HASH_PATH, &json!({ "path": path.to_string_lossy() }))
            .await?;
        hashed_of(&v).ok_or_else(bad_answer)
    }

    async fn trash(
        &self,
        top: &Path,
        rel: &str,
        entry: Option<&str>,
        forever: bool,
    ) -> Result<Option<String>, SideError> {
        let body = json!({
            "top": top.to_string_lossy(),
            "rel": rel,
            "entry": entry,
            "forever": forever,
        });
        let v = self.post(TRASH_PATH, &body).await?;
        Ok(string_of(&v, "entry"))
    }

    async fn check(&self, dest: &Path, items: &[Incoming]) -> Result<Checked, SideError> {
        let items: Vec<Value> = items
            .iter()
            .map(|i| json!({"rel": i.rel, "kind": kind_name(i.kind)}))
            .collect();
        let v = self
            .post(
                CHECK_PATH,
                &json!({"dest": dest.to_string_lossy(), "items": items}),
            )
            .await?;
        checked_of(&v).ok_or_else(bad_answer)
    }

    async fn part_length(&self, id: &FileId, dest: &Path) -> Result<u64, SideError> {
        let query = format!("{PART_PATH}?id={}&dest={}", id.as_str(), path_param(dest));
        let v = self.get(&query).await?;
        v.get("length")
            .and_then(Value::as_u64)
            .ok_or_else(bad_answer)
    }

    async fn write(
        &self,
        id: &FileId,
        dest: &Path,
        offset: u64,
        len: u64,
        body: ByteStream,
    ) -> Result<(), SideError> {
        let query = format!(
            "{PART_PATH}?id={}&dest={}&offset={offset}",
            id.as_str(),
            path_param(dest)
        );
        let (body, broke) = Watched::new(body);
        let sent = self
            .client
            .send_stream(Method::PUT, &query, len, Body::from_stream(body))
            .await;
        // The request fails as if the machine were gone when it was the body that stopped.
        let source_broke = broke.load(Ordering::SeqCst);
        let resp = match sent {
            Err(_) if source_broke => return written(true, offset, len, 0),
            Err(e) => return Err(e.into()),
            Ok(resp) => resp,
        };
        let after = json_of(resp)
            .await?
            .get("length")
            .and_then(Value::as_u64)
            .ok_or_else(bad_answer)?;
        written(source_broke, offset, len, after)
    }

    async fn finish(&self, f: &Finish) -> Result<PathBuf, SideError> {
        let body = json!({
            "id": f.id.as_str(),
            "dest": f.dest.to_string_lossy(),
            "kind": kind_name(f.kind),
            "size": f.size,
            "sha256": f.sha256,
            "mtime": f.mtime,
            "mode": f.mode,
            "target": f.target,
            "conflict": conflict_name(f.conflict),
        });
        path_of(&self.post(FINISH_PATH, &body).await?)
    }

    async fn put_small(&self, f: &Finish, body: Bytes) -> Result<PathBuf, SideError> {
        let mut query = format!(
            "{FILE_PATH}?id={}&dest={}&size={}&sha256={}&mtime={}&conflict={}",
            f.id.as_str(),
            path_param(&f.dest),
            f.size.unwrap_or(body.len() as u64),
            f.sha256.as_deref().unwrap_or_default(),
            f.mtime.unwrap_or_default(),
            conflict_name(f.conflict),
        );
        if let Some(mode) = f.mode {
            query.push_str(&format!("&mode={mode}"));
        }
        let len = body.len() as u64;
        let resp = self
            .client
            .send_stream(Method::PUT, &query, len, Body::from(body))
            .await?;
        path_of(&json_of(resp).await?)
    }

    async fn discard(&self, parts: &[Part]) -> Result<(), SideError> {
        for batch in discard_batches(parts) {
            self.post(DISCARD_PATH, &batch).await?;
        }
        Ok(())
    }
}

fn hashed_of(v: &Value) -> Option<Hashed> {
    Some(Hashed {
        sha256: string_of(v, "sha256")?,
        size: v.get("size")?.as_u64()?,
        mtime: v.get("mtime")?.as_i64()?,
    })
}
