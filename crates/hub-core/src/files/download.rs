//! `GET /api/files/download`: a file as it is on disk, under its own name; a folder, or several
//! items handed over first ([`batch`]), as a zip written while it is read, so the download
//! starts at once.

pub(crate) mod batch;

use std::cell::Cell;
use std::collections::HashSet;
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use axum::Extension;
use axum::body::{Body, Bytes};
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use futures_util::Stream;
use serde::Deserialize;
use tokio::io::AsyncReadExt;
use tokio::sync::mpsc;
use tokio_util::io::ReaderStream;
use zip::write::{SimpleFileOptions, StreamWriter};
use zip::{CompressionMethod, ZipWriter};

use super::FileError;
use crate::auth::Auth;
use crate::error::ApiError;
use crate::server::AppState;

pub(crate) const DOWNLOAD_PATH: &str = "/api/files/download";

/// The name of the list of what a zip left out, at its top.
pub(crate) const SKIPPED_NAME: &str = "_skipped.txt";
/// The most one piece of a zip on its way to the browser holds.
const CHUNK: usize = 64 * 1024;
/// How many pieces wait for the browser before reading the folder pauses.
const QUEUE: usize = 8;
/// From this size on an entry needs ZIP64; a stream cannot go back and switch it on later.
const ZIP64_FROM: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Deserialize)]
pub(crate) struct DownloadQuery {
    path: Option<String>,
    batch: Option<String>,
}

/// `GET /api/files/download?path=<abs>`: the file's bytes, or the folder as a zip, as an
/// attachment. `?batch=<code>` instead: the items handed over for the code, as one zip.
pub(crate) async fn download(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    query: Result<Query<DownloadQuery>, QueryRejection>,
) -> Response {
    if let Err(e) = crate::auth::allow_browser(auth.as_deref(), &headers) {
        return e.into_response();
    }
    let Ok(Query(query)) = query else {
        return ApiError::bad_request("Bad query.").into_response();
    };
    match (query.batch, query.path.is_some()) {
        (Some(_), true) => {
            return ApiError::bad_request("Give a path or a batch, not both.").into_response();
        }
        (Some(code), false) => {
            return match batch::take(&state, auth.as_deref(), &code) {
                Ok(paths) => items(paths),
                Err(e) => e.into_response(),
            };
        }
        (None, _) => {}
    }
    let Some(home) = state.config.home.as_deref() else {
        return state
            .internal("download a file", hub_platform::NO_HOME_MESSAGE)
            .into_response();
    };
    let path = match super::normalize_path(query.path.as_deref().unwrap_or(""), home) {
        Ok(path) => path,
        Err(e) => return e.into_response(),
    };
    let meta = match tokio::fs::metadata(&path).await {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return FileError::NotFound.into_api().into_response();
        }
        Err(_) => return FileError::Unreadable.into_api().into_response(),
    };
    if meta.is_dir() {
        return folder(path).await;
    }
    if !meta.is_file() {
        return FileError::NotAFile.into_api().into_response();
    }
    file(&path).await
}

async fn file(path: &Path) -> Response {
    let (file, meta) = match super::open_regular(path).await {
        Ok(opened) => opened,
        Err(e) => return e.into_api().into_response(),
    };
    let len = meta.len();
    // A file that grows while it is sent must not run past the length already promised.
    let mut resp = Body::from_stream(ReaderStream::new(file.take(len))).into_response();
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    h.insert(header::CONTENT_DISPOSITION, disposition(&name_of(path)));
    resp
}

async fn folder(path: PathBuf) -> Response {
    // Once the zip has started, an error can only cut it off; a folder that cannot be listed at
    // all is said before.
    if tokio::fs::read_dir(&path).await.is_err() {
        return FileError::Unreadable.into_api().into_response();
    }
    let name = format!("{}.zip", name_of(&path));
    zip_response(zip_stream(RealDisk, path), &name)
}

/// Several items as one zip, each at its top under its own name, named after the folder they
/// share (`files.zip` when they are in different ones).
fn items(paths: Vec<PathBuf>) -> Response {
    let mut parents = paths.iter().map(|p| p.parent());
    let first = parents.next().flatten();
    let name = match first {
        Some(parent) if parents.all(|p| p == Some(parent)) => format!("{}.zip", name_of(parent)),
        _ => "files.zip".to_string(),
    };
    zip_response(zip_stream_of(RealDisk, Tops::Items(paths)), &name)
}

fn zip_response(
    stream: impl Stream<Item = io::Result<Bytes>> + Send + 'static,
    name: &str,
) -> Response {
    let mut resp = Body::from_stream(stream).into_response();
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/zip"),
    );
    h.insert(header::CONTENT_DISPOSITION, disposition(name));
    resp
}

/// The name a download of `path` is saved under, without `.zip`: its last part, or for a root,
/// what [`root_name`] makes of it.
fn name_of(path: &Path) -> String {
    match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => root_name(&path.to_string_lossy()),
    }
}

/// The name of a root, which has no last part: `/` is `root`, `C:\` is `C`, and `\\nas\docs\`
/// is `docs`.
pub(crate) fn root_name(path: &str) -> String {
    let last = path
        .split(['/', '\\'])
        .rfind(|part| !part.is_empty())
        .unwrap_or("");
    let last = last.strip_suffix(':').unwrap_or(last);
    if last.is_empty() {
        "root".to_string()
    } else {
        last.to_string()
    }
}

/// `attachment; filename*=UTF-8''<name>`: RFC 5987, so any name survives whatever the browser.
fn disposition(name: &str) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "attachment; filename*=UTF-8''{}",
        encode_name(name)
    ))
    .unwrap_or_else(|_| HeaderValue::from_static("attachment"))
}

/// Every UTF-8 byte of `name` but `A-Z a-z 0-9 - . _ ~` as `%XX`.
pub(crate) fn encode_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// ---- the zip ----

/// What a path is, links followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Dir,
    File {
        len: u64,
    },
    /// A FIFO, a socket, a device: never opened, since opening a FIFO waits for a writer.
    Other,
}

/// How a folder is read while it is zipped; the tests put failures in.
pub(crate) trait Disk {
    fn kind(&self, path: &Path) -> io::Result<Kind>;
    fn names(&self, dir: &Path) -> io::Result<Vec<OsString>>;
    fn canonical(&self, path: &Path) -> io::Result<PathBuf>;
    fn open(&self, path: &Path) -> io::Result<Box<dyn Read>>;
}

pub(crate) struct RealDisk;

impl Disk for RealDisk {
    fn kind(&self, path: &Path) -> io::Result<Kind> {
        let meta = std::fs::metadata(path)?;
        Ok(if meta.is_dir() {
            Kind::Dir
        } else if meta.is_file() {
            Kind::File { len: meta.len() }
        } else {
            Kind::Other
        })
    }

    fn names(&self, dir: &Path) -> io::Result<Vec<OsString>> {
        std::fs::read_dir(dir)?
            .map(|entry| entry.map(|e| e.file_name()))
            .collect()
    }

    fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
        std::fs::canonicalize(path)
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn Read>> {
        Ok(Box::new(std::fs::File::open(path)?))
    }
}

/// One piece of the zip on its way to the response.
enum Piece {
    Data(Bytes),
    Failed(io::Error),
    Done,
}

/// What a zip holds at its top.
pub(crate) enum Tops {
    /// What is in this folder, by the paths under it.
    Folder(PathBuf),
    /// These items, each under its own name, in this order.
    Items(Vec<PathBuf>),
}

/// The zip of the folder `root`; see [`zip_stream_of`].
pub(crate) fn zip_stream<D: Disk + Send + 'static>(
    disk: D,
    root: PathBuf,
) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static {
    zip_stream_of(disk, Tops::Folder(root))
}

/// The zip of `tops`, written on a blocking thread while the response reads it. The stream ends
/// cleanly only once the zip is whole; any failure, a panic included, ends it with an error, so
/// the response is cut off without the chunked ending and the browser marks the download failed.
pub(crate) fn zip_stream_of<D: Disk + Send + 'static>(
    disk: D,
    tops: Tops,
) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static {
    let (tx, rx) = mpsc::channel(QUEUE);
    tokio::task::spawn_blocking(move || {
        let mut out = ChannelWriter {
            tx,
            buf: Vec::with_capacity(CHUNK),
        };
        let piece = match write_zip_of(&disk, &tops, &mut out).and_then(|()| out.flush()) {
            Ok(()) => Piece::Done,
            Err(e) => Piece::Failed(e),
        };
        // Nobody to tell when the browser went away.
        let _ = out.tx.blocking_send(piece);
    });
    futures_util::stream::unfold(Some(rx), |rx| async move {
        let mut rx = rx?;
        match rx.recv().await {
            Some(Piece::Data(bytes)) => Some((Ok(bytes), Some(rx))),
            Some(Piece::Failed(e)) => Some((Err(e), None)),
            Some(Piece::Done) => None,
            None => Some((Err(io::Error::other("the zip stopped")), None)),
        }
    })
}

/// Hands what the zip writes to the response in pieces of up to [`CHUNK`] bytes, waiting while
/// the browser is behind.
struct ChannelWriter {
    tx: mpsc::Sender<Piece>,
    buf: Vec<u8>,
}

impl ChannelWriter {
    fn send(&mut self) -> io::Result<()> {
        let piece = std::mem::replace(&mut self.buf, Vec::with_capacity(CHUNK));
        self.tx
            .blocking_send(Piece::Data(Bytes::from(piece)))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "the download was cancelled"))
    }
}

impl Write for ChannelWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = data.len().min(CHUNK - self.buf.len());
        self.buf.extend_from_slice(&data[..n]);
        if self.buf.len() == CHUNK {
            self.send()?;
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.buf.is_empty() {
            Ok(())
        } else {
            self.send()
        }
    }
}

/// Passes writes through until one fails or the zip is given up, then swallows them: a dropped
/// `ZipWriter` finishes the archive, and a cut-off zip must not end with a central directory.
struct Gate<W> {
    inner: W,
    shut: Rc<Cell<bool>>,
}

impl<W: Write> Write for Gate<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.shut.get() {
            return Ok(data.len());
        }
        self.inner.write(data).inspect_err(|_| self.shut.set(true))
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.shut.get() {
            return Ok(());
        }
        self.inner.flush().inspect_err(|_| self.shut.set(true))
    }
}

type Zip<W> = ZipWriter<StreamWriter<Gate<W>>>;

/// Writes the zip of the folder `root` to `out`: its files and folders by their path under
/// `root`, then [`SKIPPED_NAME`] listing what was left out. An error means the zip is cut off
/// where it stands.
#[cfg(test)]
pub(crate) fn write_zip<W: Write>(disk: &impl Disk, root: &Path, out: W) -> io::Result<()> {
    write_zip_of(disk, &Tops::Folder(root.to_path_buf()), out)
}

/// [`write_zip`] of any [`Tops`].
pub(crate) fn write_zip_of<W: Write>(disk: &impl Disk, tops: &Tops, out: W) -> io::Result<()> {
    let shut = Rc::new(Cell::new(false));
    let mut zip = ZipWriter::new_stream(Gate {
        inner: out,
        shut: shut.clone(),
    });
    if let Err(e) = pack(disk, tops, &mut zip) {
        shut.set(true);
        return Err(e);
    }
    zip.finish().map_err(zip_error)?;
    Ok(())
}

fn zip_error(e: zip::result::ZipError) -> io::Error {
    match e {
        zip::result::ZipError::Io(e) => e,
        other => io::Error::other(other),
    }
}

/// A folder being walked: its path in the zip (ending in `/`, empty for the top), what it really
/// is (`None` for the top of a [`Tops::Items`] zip, which is no folder), and the items still to
/// go with their names.
struct Level {
    prefix: String,
    canonical: Option<PathBuf>,
    items: std::vec::IntoIter<(PathBuf, String)>,
}

/// Why something was left out, as `_skipped.txt` says it.
fn reason(e: &io::Error) -> &'static str {
    match e.kind() {
        io::ErrorKind::NotFound => "missing",
        _ => "permission denied",
    }
}

/// Whether a folder whose real path is `canonical` is one of the folders it is in, or above
/// them: following it would never end.
pub(crate) fn is_loop<'a>(ancestors: impl IntoIterator<Item = &'a Path>, canonical: &Path) -> bool {
    ancestors.into_iter().any(|a| a.starts_with(canonical))
}

/// What is in `dir`, in name order.
fn sorted_items(disk: &impl Disk, dir: &Path) -> io::Result<std::vec::IntoIter<(PathBuf, String)>> {
    let mut names = disk.names(dir)?;
    names.sort();
    let items: Vec<(PathBuf, String)> = names
        .into_iter()
        .map(|n| (dir.join(&n), n.to_string_lossy().into_owned()))
        .collect();
    Ok(items.into_iter())
}

fn pack<W: Write>(disk: &impl Disk, tops: &Tops, zip: &mut Zip<W>) -> io::Result<()> {
    let mut skipped = String::new();
    let mut taken = HashSet::new();
    let top = match tops {
        Tops::Folder(root) => Level {
            prefix: String::new(),
            canonical: Some(disk.canonical(root)?),
            items: sorted_items(disk, root)?,
        },
        Tops::Items(paths) => Level {
            prefix: String::new(),
            canonical: None,
            items: paths
                .iter()
                .map(|p| (p.clone(), name_of(p)))
                .collect::<Vec<_>>()
                .into_iter(),
        },
    };
    let mut stack = vec![top];
    while let Some(level) = stack.last_mut() {
        let Some((path, name)) = level.items.next() else {
            stack.pop();
            continue;
        };
        let rel = format!("{}{name}", level.prefix);
        let mut skip = |why: &str| skipped.push_str(&format!("{rel} \u{2014} {why}\n"));
        match disk.kind(&path) {
            Err(e) => skip(reason(&e)),
            Ok(Kind::Other) => skip("not a regular file"),
            Ok(Kind::File { len }) => match disk.open(&path) {
                Err(e) => skip(reason(&e)),
                Ok(mut reader) => {
                    let options = SimpleFileOptions::default()
                        .compression_method(CompressionMethod::Deflated)
                        .large_file(len >= ZIP64_FROM);
                    zip.start_file(unique(&mut taken, rel), options)
                        .map_err(zip_error)?;
                    io::copy(&mut reader, zip)?;
                }
            },
            Ok(Kind::Dir) => {
                let canonical = match disk.canonical(&path) {
                    Ok(canonical) => canonical,
                    Err(e) => {
                        skip(reason(&e));
                        continue;
                    }
                };
                if is_loop(
                    stack.iter().filter_map(|l| l.canonical.as_deref()),
                    &canonical,
                ) {
                    skip("link loop");
                    continue;
                }
                let items = match sorted_items(disk, &path) {
                    Ok(items) => items,
                    Err(e) => {
                        skip(reason(&e));
                        continue;
                    }
                };
                let prefix = unique(&mut taken, format!("{rel}/"));
                zip.add_directory(prefix.as_str(), SimpleFileOptions::default())
                    .map_err(zip_error)?;
                stack.push(Level {
                    prefix,
                    canonical: Some(canonical),
                    items,
                });
            }
        }
    }
    if !skipped.is_empty() {
        let name = unique(&mut taken, SKIPPED_NAME.to_string());
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file(name, options).map_err(zip_error)?;
        zip.write_all(skipped.as_bytes())?;
    }
    Ok(())
}

/// `name`, or when the zip already has it, `name (2)`, `name (3)`… before its extension. A zip
/// cannot hold one name twice, and two names can become one: names that are not UTF-8 are
/// written lossily, and the folder may hold a `_skipped.txt` of its own.
fn unique(taken: &mut HashSet<String>, name: String) -> String {
    if taken.insert(name.clone()) {
        return name;
    }
    let (body, slash) = match name.strip_suffix('/') {
        Some(body) => (body, "/"),
        None => (name.as_str(), ""),
    };
    let base_at = body.rfind('/').map_or(0, |i| i + 1);
    let ext_at = match body[base_at..].rfind('.') {
        Some(i) if i > 0 && slash.is_empty() => base_at + i,
        _ => body.len(),
    };
    let (stem, ext) = body.split_at(ext_at);
    (2u64..)
        .map(|n| format!("{stem} ({n}){ext}{slash}"))
        .find(|candidate| taken.insert(candidate.clone()))
        .unwrap_or(name)
}

#[cfg(test)]
mod tests;
