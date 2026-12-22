//! What one job does: checking its sources, asking about conflicts, then copying or moving.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::future::Future;
use std::io;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, ReadBuf};
use tokio::sync::oneshot;

use super::{Cell, JobState, Jobs, Op};
use crate::files::list::Kind;
use crate::files::manage::conflicts::{self, Answer, Conflict, Incoming, existing_kind};
use crate::files::manage::errors::{ItemCode, ItemError};
use crate::files::manage::names::keep_both;
use crate::files::manage::place::{
    EntryKind, OnExists, children, walk_no_follow, write_part_then_place,
};
use crate::files::manage::protect::Protected;
use crate::files::roots;
use crate::files::trash::Reason;
use crate::files::trash::merge::{MergeStep, merge_move};

/// The shortest time between two progress events of one job.
const GAP: Duration = Duration::from_secs(1);

/// What opens a source file for reading; tests make it fail or stall.
#[async_trait::async_trait]
pub(crate) trait Opener: Send + Sync {
    async fn open(&self, path: &Path) -> io::Result<Box<dyn AsyncRead + Unpin + Send>>;
}

pub(crate) struct FileOpener;

#[async_trait::async_trait]
impl Opener for FileOpener {
    async fn open(&self, path: &Path) -> io::Result<Box<dyn AsyncRead + Unpin + Send>> {
        Ok(Box::new(tokio::fs::File::open(path).await?))
    }
}

/// One source as the check found it.
struct Source {
    path: PathBuf,
    name: String,
    /// A copy into the folder it is in: it gets a `name (n)` of its own (decision 21).
    auto: bool,
    files: u64,
    bytes: u64,
}

#[derive(Default)]
struct Checked {
    sources: Vec<Source>,
    conflicts: Vec<Conflict>,
    total: u64,
    total_bytes: u64,
    results: Vec<(String, ItemError)>,
    /// Folders at the destination the paste would merge into that Hub keeps to itself; set
    /// aside with `PATH_LOCKED`.
    locked: HashSet<String>,
    /// Conflicts whose item at the destination holds a source: replacing it would put the
    /// source in the trash.
    holders: HashSet<String>,
}

pub(super) async fn run(jobs: Arc<Jobs>, cell: Arc<Cell>, sources: Vec<PathBuf>, dest: PathBuf) {
    let op = cell.lock().op;
    let protected = (jobs.protected)().await;
    let checked = {
        let dest = dest.clone();
        tokio::task::spawn_blocking(move || check(op, &sources, &dest, protected)).await
    };
    let checked = match checked {
        Ok(checked) => checked,
        Err(e) => {
            cell.lock().add_result(
                String::new(),
                ItemError::new(ItemCode::Failed, e.to_string()),
            );
            jobs.finish(&cell, JobState::Done);
            return;
        }
    };
    {
        let mut job = cell.lock();
        job.total = checked.total;
        job.total_bytes = checked.total_bytes;
        for (rel, e) in checked.results {
            job.add_result(rel, e);
        }
    }
    #[cfg(test)]
    {
        let hook = jobs
            .after_checking
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(hook) = hook {
            hook();
        }
    }
    if cell.cancel.is_cancelled() {
        jobs.finish(&cell, JobState::Cancelled);
        return;
    }
    let answers = if checked.conflicts.is_empty() {
        let mut job = cell.lock();
        job.state = JobState::Running;
        jobs.publish_job(&job);
        HashMap::new()
    } else {
        let (tx, rx) = oneshot::channel();
        *cell.answers.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
        {
            let mut job = cell.lock();
            job.conflicts = checked.conflicts.clone();
            job.state = JobState::Asking;
            jobs.publish_job(&job);
        }
        tokio::select! {
            answers = rx => match answers {
                Ok(answers) => answers,
                Err(_) => {
                    jobs.finish(&cell, JobState::Cancelled);
                    return;
                }
            },
            _ = cell.cancel.cancelled() => {
                jobs.finish(&cell, JobState::Cancelled);
                return;
            }
        }
    };

    cell.dirty.store(false, Ordering::SeqCst);
    let ticker = tokio::spawn(tick(jobs.clone(), cell.clone()));
    let mut work = Work {
        jobs: &jobs,
        cell: &cell,
        op,
        dest: &dest,
        conflicts: checked.conflicts.iter().map(|c| c.rel.clone()).collect(),
        locked: checked.locked.clone(),
        holders: checked.holders.clone(),
        answers,
        stopped: false,
        renamed: Vec::new(),
    };
    for source in &checked.sources {
        if work.stop_here() {
            break;
        }
        let moves = work.source(source).await;
        if op == Op::Move {
            roots::moved(&jobs.roots, moves).await;
        }
    }
    let stopped = work.stop_here();
    ticker.abort();
    let state = if stopped {
        JobState::Cancelled
    } else {
        JobState::Done
    };
    jobs.finish(&cell, state);
}

/// Sends the job's progress at most once a [`GAP`], and only when there was some.
async fn tick(jobs: Arc<Jobs>, cell: Arc<Cell>) {
    let mut every = tokio::time::interval_at(tokio::time::Instant::now() + GAP, GAP);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        if cell.dirty.swap(false, Ordering::SeqCst) {
            let job = cell.lock();
            if job.state == JobState::Running {
                jobs.publish_job(&job);
            }
        }
    }
}

/// Counts the sources, finds what clashes at `dest`, and sets aside what cannot be done.
fn check(
    op: Op,
    sources: &[PathBuf],
    dest: &Path,
    protected: Result<Protected, String>,
) -> Checked {
    let dest_real = fs::canonicalize(dest).ok();
    let mut out = Checked::default();
    let mut incoming: Vec<Incoming> = Vec::new();
    for path in sources {
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            out.results.push((
                path.to_string_lossy().into_owned(),
                ItemError::new(ItemCode::Failed, "This is not a file name."),
            ));
            continue;
        };
        if let Err(e) = fs::symlink_metadata(path) {
            out.results.push((name, ItemError::from_io(&e)));
            continue;
        }
        let refused = match &protected {
            Ok(p) if op == Op::Move => p
                .item_lock(path)
                .map(|l| ItemError::new(ItemCode::PathLocked, l.message())),
            Ok(_) => None,
            Err(e) => Some(ItemError::new(ItemCode::Failed, e.clone())),
        };
        if let Some(e) = refused {
            out.results.push((name, e));
            continue;
        }
        let in_dest = dest_real.is_some()
            && path.parent().and_then(|p| fs::canonicalize(p).ok()) == dest_real;
        if in_dest && op == Op::Move {
            continue;
        }
        let mut source = Source {
            path: path.clone(),
            name: name.clone(),
            auto: in_dest,
            files: 0,
            bytes: 0,
        };
        let mut last_dir = name.clone();
        for entry in walk_no_follow(path) {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    out.results.push((last_dir.clone(), ItemError::from_io(&e)));
                    continue;
                }
            };
            let rel = if entry.rel.is_empty() {
                name.clone()
            } else {
                format!("{name}/{}", entry.rel)
            };
            match entry.kind {
                EntryKind::Dir => last_dir = rel.clone(),
                EntryKind::File => {
                    source.files += 1;
                    source.bytes += entry.len;
                }
                EntryKind::Link | EntryKind::Other => source.files += 1,
            }
            if !source.auto {
                incoming.push(Incoming {
                    rel,
                    is_dir: entry.kind == EntryKind::Dir,
                });
            }
        }
        out.total += source.files;
        out.total_bytes += source.bytes;
        out.sources.push(source);
    }
    if let Ok(protected) = &protected {
        set_aside_locked(&mut out, protected, dest, &incoming);
    }
    let locked = &out.locked;
    out.conflicts = conflicts::find(dest, &incoming)
        .into_iter()
        .filter(|c| !locked.iter().any(|l| is_under(&c.rel, l)))
        .collect();
    let sources_real: Vec<PathBuf> = out
        .sources
        .iter()
        .filter_map(|s| resolved(&s.path))
        .collect();
    for conflict in &out.conflicts {
        let holds = resolved(&under(dest, &conflict.rel))
            .is_some_and(|at| sources_real.iter().any(|s| s.starts_with(&at)));
        if holds {
            out.holders.insert(conflict.rel.clone());
        }
    }
    out
}

/// Every folder already at the destination that the paste would merge into and that Hub keeps
/// to itself. Checking `dest` alone misses one met further down: a folder named like the data
/// folder pasted into its parent, or a link into a trash folder.
fn set_aside_locked(out: &mut Checked, protected: &Protected, dest: &Path, incoming: &[Incoming]) {
    for item in incoming.iter().filter(|i| i.is_dir) {
        if out.locked.iter().any(|l| is_under(&item.rel, l)) {
            continue;
        }
        let at = under(dest, &item.rel);
        if existing_kind(&at) != Some(Kind::Dir) {
            continue;
        }
        if let Some(lock) = protected.inside_lock_kind(&at) {
            out.results.push((
                item.rel.clone(),
                ItemError::new(ItemCode::PathLocked, lock.message()),
            ));
            out.locked.insert(item.rel.clone());
        }
    }
}

/// Whether `rel` is `base` or under it.
fn is_under(rel: &str, base: &str) -> bool {
    rel == base
        || rel
            .strip_prefix(base)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn under(dest: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .fold(dest.to_path_buf(), |p, part| p.join(part))
}

/// The item at `path` as one spelling: its folder resolved, the item itself not, so a link is
/// judged by where it is rather than by what it points to (decision 26).
pub(super) fn resolved(path: &Path) -> Option<PathBuf> {
    let (parent, name) = (path.parent()?, path.file_name()?);
    fs::symlink_metadata(path).ok()?;
    let item = fs::canonicalize(parent).ok()?.join(name);
    match fs::symlink_metadata(&item) {
        Ok(meta) if meta.is_dir() => fs::canonicalize(&item).ok(),
        _ => Some(item),
    }
}

/// What a replace that would take a source with it is recorded as.
fn holds_a_source() -> ItemError {
    ItemError::new(
        ItemCode::Failed,
        "Can't replace a folder that holds an item being pasted.",
    )
}

/// The files (links and other items that are not folders included) under `path` and the bytes
/// of its regular files, as the check counts them.
fn count(path: &Path) -> (u64, u64) {
    walk_no_follow(path)
        .filter_map(Result::ok)
        .filter(|e| e.kind != EntryKind::Dir)
        .fold((0, 0), |(n, b), e| {
            (n + 1, b + if e.kind == EntryKind::File { e.len } else { 0 })
        })
}

/// `dest/<a free name (n) for name>`, the name beside `dest`'s items.
fn keep_both_at(dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    let taken = |c: &str| existing_kind(&dir.join(c)).is_some();
    dir.join(keep_both(name, is_dir, &taken))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> io::Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(io::Error::other)
}

/// Deletes the link at `path` itself. A link to a folder (and a junction) is a folder entry on
/// Windows, which `remove_file` refuses; `remove_dir_all` is not used, as it could follow it.
fn remove_link(path: &Path) -> io::Result<()> {
    fs::remove_file(path).or_else(|_| fs::remove_dir(path))
}

/// A source being read, counted into the job's bytes as it goes.
struct Counting<'a> {
    inner: Box<dyn AsyncRead + Unpin + Send>,
    cell: &'a Cell,
    read: &'a AtomicU64,
}

impl AsyncRead for Counting<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let polled = Pin::new(&mut self.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = polled {
            let n = (buf.filled().len() - before) as u64;
            if n > 0 {
                self.read.fetch_add(n, Ordering::SeqCst);
                self.cell.lock().bytes += n;
                self.cell.dirty.store(true, Ordering::SeqCst);
            }
        }
        polled
    }
}

struct Work<'a> {
    jobs: &'a Jobs,
    cell: &'a Cell,
    op: Op,
    dest: &'a Path,
    conflicts: HashSet<String>,
    locked: HashSet<String>,
    holders: HashSet<String>,
    answers: HashMap<String, Answer>,
    stopped: bool,
    /// Of the source being worked on: the folders (links to a folder included) not put at their
    /// own name under the destination, each with where it went.
    renamed: Vec<(PathBuf, PathBuf)>,
}

impl Work<'_> {
    fn stop_here(&mut self) -> bool {
        if self.cell.cancel.is_cancelled() {
            self.stopped = true;
        }
        self.stopped
    }

    fn fail(&self, rel: String, e: ItemError) {
        self.cell.lock().add_result(rel, e);
    }

    fn progress(&self, f: impl FnOnce(&mut super::Job)) {
        f(&mut self.cell.lock());
        self.cell.dirty.store(true, Ordering::SeqCst);
    }

    /// Puts one source at the destination. Gives where its folders went: the source itself and
    /// those under it that got a new name. One skipped or failed is given too, as if it went.
    async fn source(&mut self, source: &Source) -> Vec<(PathBuf, PathBuf)> {
        self.renamed.clear();
        self.put(source).await;
        let mut moves = std::mem::take(&mut self.renamed);
        if !moves.iter().any(|(from, _)| *from == source.path) {
            moves.push((source.path.clone(), self.dest.join(&source.name)));
        }
        moves
    }

    async fn put(&mut self, source: &Source) {
        if self.op == Op::Move && self.same_volume(&source.path).await {
            return self.merge(source).await;
        }
        let target = if source.auto {
            let (dir, name, path) = (
                self.dest.to_path_buf(),
                source.name.clone(),
                source.path.clone(),
            );
            match blocking(move || {
                let is_dir = fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir());
                keep_both_at(&dir, &name, is_dir)
            })
            .await
            {
                Ok(target) => target,
                Err(e) => return self.fail(source.name.clone(), ItemError::from_io(&e)),
            }
        } else {
            self.dest.join(&source.name)
        };
        self.item(
            source.path.clone(),
            target,
            source.name.clone(),
            source.auto,
        )
        .await;
    }

    /// Whether `path`'s folder is on `dest`'s drive; when either cannot be told, it is not, and
    /// the item is copied and then deleted.
    async fn same_volume(&self, path: &Path) -> bool {
        let Some(parent) = path.parent().map(Path::to_path_buf) else {
            return false;
        };
        let (volumes, dest) = (self.jobs.volumes.clone(), self.dest.to_path_buf());
        blocking(
            move || match (volumes.volume_of(&parent), volumes.volume_of(&dest)) {
                (Ok(a), Ok(b)) => a.id == b.id,
                _ => false,
            },
        )
        .await
        .unwrap_or(false)
    }

    /// A move on one drive: renames, merging into folders already there (detail 19).
    async fn merge(&mut self, source: &Source) {
        let n = source.name.as_str();
        let key = |rel: &str| -> Option<String> {
            if rel == n {
                Some(String::new())
            } else {
                Some(rel.strip_prefix(n)?.strip_prefix('/')?.to_string())
            }
        };
        let mut answers: HashMap<String, Answer> = HashMap::new();
        for rel in &self.conflicts {
            let Some(k) = key(rel) else { continue };
            let mut answer = self.answers.get(rel).copied().unwrap_or(Answer::Skip);
            if answer == Answer::Replace && self.holders.contains(rel) {
                self.fail(rel.clone(), holds_a_source());
                answer = Answer::Skip;
            }
            answers.insert(k, answer);
        }
        // `merge_move` leaves alone what it is told to skip, a folder to merge into as well.
        for rel in &self.locked {
            if let Some(k) = key(rel) {
                answers.insert(k, Answer::Skip);
            }
        }
        let (start_done, start_bytes) = {
            let job = self.cell.lock();
            (job.done, job.bytes)
        };
        let cell = self.cell;
        let mut on_item = |step: &MergeStep| {
            {
                let mut job = cell.lock();
                job.done += step.files;
                job.ok += step.files;
                job.bytes += step.bytes;
                job.current = Some(if step.rel.is_empty() {
                    n.to_string()
                } else {
                    format!("{n}/{}", step.rel)
                });
            }
            cell.dirty.store(true, Ordering::SeqCst);
            if cell.cancel.is_cancelled() {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        let summary = merge_move(
            &source.path,
            &self.dest.join(n),
            &answers,
            &*self.jobs.trash,
            &mut on_item,
        )
        .await;
        self.renamed = summary.renamed;
        if let Some(at) = summary.top_dest {
            self.renamed.push((source.path.clone(), at));
        }
        for (rel, e) in summary.errors {
            let rel = if rel.is_empty() {
                n.to_string()
            } else {
                format!("{n}/{rel}")
            };
            self.fail(rel, e);
        }
        if !self.stop_here() {
            // What was skipped or failed counts as dealt with; a link's own size, which the
            // move counts, does not count as bytes.
            self.progress(|job| {
                job.done = start_done + source.files;
                job.bytes = start_bytes + source.bytes;
            });
        }
    }

    /// Copies (or, for a move to another drive, copies then deletes) the item at `s` to `t`.
    /// `rel` is its path under the destination as the conflicts name it; `auto` items have a
    /// new name and no conflicts.
    fn item(
        &mut self,
        s: PathBuf,
        t: PathBuf,
        rel: String,
        auto: bool,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            if self.stop_here() {
                return;
            }
            // Set aside, and told, by the check.
            if !auto && self.locked.contains(&rel) {
                return;
            }
            let mut t = t;
            if !auto && self.conflicts.contains(&rel) {
                match self.answers.get(&rel).copied() {
                    None | Some(Answer::Skip) => return self.skip(&s).await,
                    Some(Answer::Replace) if self.holders.contains(&rel) => {
                        return self.fail(rel, holds_a_source());
                    }
                    Some(Answer::Replace) => {
                        match self.jobs.trash.put(&t, Reason::Replaced).await {
                            Ok(_) => {}
                            // Gone already: the place is free all the same (detail 32).
                            Err(e) if e.code == ItemCode::ItemGone => {}
                            Err(e) => return self.fail(rel, e),
                        }
                    }
                    Some(Answer::Keep) => {
                        let (from, to) = (s.clone(), t.clone());
                        let kept = blocking(move || {
                            let is_dir = fs::symlink_metadata(&from).is_ok_and(|m| m.is_dir());
                            let dir = to.parent().unwrap_or(&to).to_path_buf();
                            let name = to.file_name().unwrap_or_default().to_string_lossy();
                            let is_folder = fs::metadata(&from).is_ok_and(|m| m.is_dir());
                            (keep_both_at(&dir, &name, is_dir), is_folder)
                        })
                        .await;
                        match kept {
                            Ok((kept, is_folder)) => {
                                t = kept;
                                if is_folder {
                                    self.renamed.push((s.clone(), t.clone()));
                                }
                            }
                            Err(e) => return self.fail(rel, ItemError::from_io(&e)),
                        }
                    }
                }
            }
            let (from, to) = (s.clone(), t.clone());
            let found = blocking(move || {
                let meta = fs::symlink_metadata(&from)?;
                Ok::<_, io::Error>((meta, existing_kind(&to)))
            })
            .await
            .and_then(|r| r);
            let (meta, existing) = match found {
                Ok(found) => found,
                Err(e) => return self.fail(rel, ItemError::from_io(&e)),
            };
            let ft = meta.file_type();
            let is_dir = ft.is_dir() && !ft.is_symlink();
            match existing {
                None if is_dir => {
                    let to = t.clone();
                    match blocking(move || fs::create_dir(&to)).await.and_then(|r| r) {
                        Ok(()) => {}
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                            return self.fail(rel, ItemError::skipped_new_conflict());
                        }
                        Err(e) => return self.fail(rel, ItemError::from_io(&e)),
                    }
                    self.children(s, t, rel, auto).await;
                }
                None if ft.is_symlink() => self.link(s, t, rel).await,
                None if ft.is_file() => self.file(s, t, rel, meta.len()).await,
                None => self.fail(rel, ItemError::new(ItemCode::Failed, "not a regular file")),
                Some(Kind::Dir) if is_dir => self.children(s, t, rel, auto).await,
                // Taken after the check: left alone (decision 16).
                Some(_) => self.fail(rel, ItemError::skipped_new_conflict()),
            }
        })
    }

    /// A branch the user chose to skip counts as dealt with.
    async fn skip(&self, s: &Path) {
        let path = s.to_path_buf();
        let (files, bytes) = blocking(move || count(&path)).await.unwrap_or((0, 0));
        self.progress(|job| {
            job.done += files;
            job.bytes += bytes;
        });
    }

    async fn children(&mut self, s: PathBuf, t: PathBuf, rel: String, auto: bool) {
        let from = s.clone();
        let names = match blocking(move || children(&from)).await.and_then(|r| r) {
            Ok(mut names) => {
                names.sort();
                names
            }
            Err(e) => return self.fail(rel, ItemError::from_io(&e)),
        };
        for name in names {
            if self.stop_here() {
                return;
            }
            let child_rel = format!("{rel}/{}", name.to_string_lossy());
            self.item(s.join(&name), t.join(&name), child_rel, auto)
                .await;
        }
        if self.op == Op::Move && !self.stop_here() {
            // Left behind when something in it stayed: not an error.
            let _ = blocking(move || fs::remove_dir(&s)).await;
        }
    }

    /// Waits as the tests ask and shows `rel` as the item being worked on; false when the job
    /// was cancelled meanwhile.
    async fn before_item(&mut self, rel: &str) -> bool {
        if let Some(delay) = self.jobs.item_delay() {
            tokio::select! {
                _ = tokio::time::sleep(delay) => {}
                _ = self.cell.cancel.cancelled() => {}
            }
        }
        if self.stop_here() {
            return false;
        }
        self.progress(|job| job.current = Some(rel.to_string()));
        true
    }

    async fn link(&mut self, s: PathBuf, t: PathBuf, rel: String) {
        if !self.before_item(&rel).await {
            return;
        }
        let (from, to) = (s.clone(), t.clone());
        match blocking(move || hub_platform::copy_link(&from, &to))
            .await
            .and_then(|r| r)
        {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                return self.fail(rel, ItemError::skipped_new_conflict());
            }
            Err(e) => return self.fail(rel, ItemError::from_io(&e)),
        }
        self.progress(|job| job.done += 1);
        if self.op == Op::Move
            && let Err(e) = blocking(move || remove_link(&s)).await.and_then(|r| r)
        {
            return self.fail(rel, ItemError::from_io(&e));
        }
        self.progress(|job| job.ok += 1);
    }

    async fn file(&mut self, s: PathBuf, t: PathBuf, rel: String, len: u64) {
        if !self.before_item(&rel).await {
            return;
        }
        let body = match self.jobs.opener.open(&s).await {
            Ok(body) => body,
            Err(e) => return self.fail(rel, ItemError::from_io(&e)),
        };
        let read = AtomicU64::new(0);
        let body = Counting {
            inner: body,
            cell: self.cell,
            read: &read,
        };
        // A cancel drops the write, and with it the part file: no half copy is left.
        let written = tokio::select! {
            biased;
            written = write_part_then_place(&t, body, Some(len), OnExists::Fail) => Some(written),
            _ = self.cell.cancel.cancelled() => None,
        };
        let take_back = || {
            let n = read.load(Ordering::SeqCst);
            self.progress(|job| job.bytes = job.bytes.saturating_sub(n));
        };
        match written {
            None => {
                take_back();
                self.stopped = true;
            }
            Some(Err(e)) => {
                take_back();
                self.fail(rel, e);
            }
            Some(Ok(_)) => {
                self.progress(|job| job.done += 1);
                if self.op == Op::Move
                    && let Err(e) = blocking(move || fs::remove_file(&s)).await.and_then(|r| r)
                {
                    return self.fail(rel, ItemError::from_io(&e));
                }
                self.progress(|job| job.ok += 1);
            }
        }
    }
}
