//! Sending files. A small one (ADR-39-5) is read whole, hashed on the way, and sent in one
//! request (I6b), up to four at a time; their results are written in the plan's order. A large
//! one goes alone, in parts written on from where Y's part ends (I5), and is put at its name
//! once its hash is right (I6).

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use axum::body::Bytes;
use futures_util::{Stream, StreamExt};
use sha2::{Digest, Sha256};
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::db::{self, ItemState};
use super::side::{BrokeOff, ByteStream, OFFSET_MISMATCH, Side, SideError};
use super::{BREAKS, Ctx, Memo, Run, SMALL_AT_ONCE, SMALL_MAX, Shared, Stop, Why};
use crate::files::manage::errors::ItemError;
use crate::files::transfer::TransferKind;
use crate::files::transfer::target::{Finish, OnConflict, Part, hex};
use crate::machines::MachineId;

const HASH_MISMATCH: &str = "HASH_MISMATCH";
const PART_MISMATCH: &str = "PART_MISMATCH";
const CHANGED: &str = "CHANGED";
/// I2's answer to an offset past the end: the file got shorter.
const RANGE_NOT_SATISFIABLE: &str = "RANGE_NOT_SATISFIABLE";

fn changed_error() -> SideError {
    let e = ItemError::changed();
    SideError::item(CHANGED, e.message)
}

/// The small files under way, by item index, in the order they were started.
#[derive(Default)]
pub(super) struct Pool {
    running: JoinSet<(usize, Small)>,
    order: VecDeque<usize>,
    done: HashMap<usize, Small>,
    /// Small files that turned large when they changed, to send once no small one is under way.
    grew: Vec<usize>,
}

/// How a small file ended.
enum Small {
    Placed {
        path: PathBuf,
        size: u64,
        mtime: i64,
    },
    Failed(SideError),
    /// It goes back to waiting its turn once machine `m` can be used.
    Wait(MachineId, Why),
    /// It changed into a large file: its new size and time.
    Grew {
        size: u64,
        mtime: i64,
    },
}

struct SmallJob {
    seq: u64,
    src: PathBuf,
    dest: PathBuf,
    size: u64,
    mtime: Option<i64>,
    mode: Option<u32>,
    conflict: OnConflict,
}

/// Why one try at a small file did not put it at Y.
enum Try {
    Changed { size: u64, mtime: i64 },
    Fault(MachineId, SideError),
}

async fn small(ctx: Arc<Ctx>, mut job: SmallJob) -> Small {
    let mut memo = ctx.memo(job.seq);
    let mut breaks = 0;
    loop {
        let e = match small_once(&ctx, &job).await {
            Ok(path) => {
                return Small::Placed {
                    path,
                    size: job.size,
                    mtime: job.mtime.unwrap_or_default(),
                };
            }
            Err(Try::Changed { size, mtime }) => {
                if memo.changed {
                    return Small::Failed(changed_error());
                }
                memo.changed = true;
                memo.replanned = Some((size, mtime));
                ctx.set_memo(job.seq, memo);
                let _ = db::set_planned(&ctx.db, &ctx.t, job.seq, size, mtime).await;
                if size > SMALL_MAX {
                    return Small::Grew { size, mtime };
                }
                job.size = size;
                job.mtime = Some(mtime);
                continue;
            }
            Err(Try::Fault(m, e)) => (m, e),
        };
        match e {
            (_, e @ SideError::Item { .. }) => {
                if e.code() != Some(HASH_MISMATCH) || memo.resent {
                    return Small::Failed(e);
                }
                memo.resent = true;
                ctx.set_memo(job.seq, memo);
            }
            (m, SideError::Machine(e)) => return Small::Wait(m, Why::Machine(e)),
            (m, SideError::Interrupted(_)) => {
                breaks += 1;
                if breaks >= BREAKS {
                    let since = *memo.since.get_or_insert_with(Instant::now);
                    ctx.set_memo(job.seq, memo);
                    return Small::Wait(m, Why::Broke(BrokeOff { since }));
                }
            }
        }
    }
}

async fn small_once(ctx: &Ctx, job: &SmallJob) -> Result<PathBuf, Try> {
    let at_x = |e| Try::Fault(ctx.from.clone(), e);
    let at_y = |e| Try::Fault(ctx.to.clone(), e);
    let x = ctx.side(&ctx.from).await.map_err(at_x)?;
    let read = x.read(&job.src, 0).await.map_err(at_x)?;
    if read.size != job.size || Some(read.mtime) != job.mtime {
        return Err(Try::Changed {
            size: read.size,
            mtime: read.mtime,
        });
    }
    let mut body = read.body;
    let mut data = Vec::with_capacity(usize::try_from(job.size).unwrap_or(0));
    let mut sha = Sha256::new();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|e| at_x(SideError::Interrupted(e.to_string())))?;
        sha.update(&chunk);
        data.extend_from_slice(&chunk);
    }
    let f = Finish {
        id: ctx.file_id(job.seq),
        dest: job.dest.clone(),
        kind: TransferKind::File,
        size: Some(job.size),
        sha256: Some(hex(&sha.finalize())),
        mtime: job.mtime,
        mode: job.mode,
        target: None,
        conflict: job.conflict,
    };
    let y = ctx.side(&ctx.to).await.map_err(at_y)?;
    y.put_small(&f, Bytes::from(data)).await.map_err(at_y)
}

/// A file's bytes on their way to Y: hashed when asked, counted as done, and noted when they
/// stop short.
struct Tap {
    inner: ByteStream,
    sha: Option<Arc<Mutex<Sha256>>>,
    shared: Arc<Shared>,
    broke: Arc<AtomicBool>,
}

impl Stream for Tap {
    type Item = std::io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let next = self.inner.as_mut().poll_next(cx);
        match &next {
            Poll::Ready(Some(Ok(chunk))) => {
                if let Some(sha) = &self.sha {
                    sha.lock().unwrap_or_else(|p| p.into_inner()).update(chunk);
                }
                self.shared
                    .inflight
                    .fetch_add(chunk.len() as u64, Ordering::SeqCst);
            }
            Poll::Ready(Some(Err(_))) => self.broke.store(true, Ordering::SeqCst),
            _ => {}
        }
        next
    }
}

/// Where a large file is.
struct Large {
    seq: u64,
    part: Part,
    size: u64,
    mtime: Option<i64>,
    /// Y's part is this long.
    k: u64,
    /// Y's part's length must be asked for first.
    need_len: bool,
    /// Written whole: only its check and placing are left.
    finishing: bool,
    sha: Option<String>,
    /// The next read from 0 gives the file's new size and time.
    adopt: bool,
    memo: Memo,
    breaks: u32,
    /// The machine of the request that broke off last.
    broke_on: Option<MachineId>,
    /// Y's part's length when the last round started.
    last_len: Option<u64>,
}

impl Large {
    /// From the start again, as nothing of it was written.
    fn restart(&mut self) {
        self.k = 0;
        self.need_len = false;
        self.finishing = false;
        self.sha = None;
        self.broke_on = None;
        self.last_len = None;
    }
}

/// What a round of a large file came to.
enum Step {
    Again,
    Placed(PathBuf),
    Failed(SideError),
}

impl Run {
    fn small_job(&self, i: usize) -> SmallJob {
        let it = &self.items[i];
        let (size, mtime) = match self.ctx.memo(it.seq).replanned {
            Some((size, mtime)) => (size, Some(mtime)),
            None => (it.size, it.mtime),
        };
        SmallJob {
            seq: it.seq,
            src: self.src(i),
            dest: self.dest(i),
            size,
            mtime,
            mode: it.mode,
            conflict: it.answer,
        }
    }

    fn launch(&self, pool: &mut Pool, i: usize) {
        let (ctx, job) = (self.ctx.clone(), self.small_job(i));
        pool.running
            .spawn(async move { (i, small(ctx, job).await) });
    }

    /// Starts small file `i` once fewer than four are under way.
    pub(super) async fn add_small(&mut self, pool: &mut Pool, i: usize) -> Result<(), Stop> {
        if !pool.grew.is_empty() {
            self.drain(pool).await?;
        }
        while pool.order.len() >= SMALL_AT_ONCE {
            self.pump(pool).await?;
        }
        // Here, not in the file's task: one file after another waits, as a large one does.
        self.ctx.delay().await;
        pool.order.push_back(i);
        self.launch(pool, i);
        Ok(())
    }

    /// Waits until no small file is under way.
    pub(super) async fn drain(&mut self, pool: &mut Pool) -> Result<(), Stop> {
        loop {
            while !pool.order.is_empty() {
                self.pump(pool).await?;
            }
            if pool.grew.is_empty() {
                return Ok(());
            }
            for i in std::mem::take(&mut pool.grew) {
                self.large(i).await?;
            }
        }
    }

    /// Takes the next small file to end, and writes the results that are next in order.
    async fn pump(&mut self, pool: &mut Pool) -> Result<(), Stop> {
        if pool.running.is_empty() {
            // Every task ended without a result (it panicked): those files are tried again.
            self.relaunch(pool);
        }
        if let Some(joined) = pool.running.join_next().await {
            match joined {
                Ok((_, Small::Wait(m, why))) => {
                    // The others are dropped too and go back to waiting their turn: what they
                    // started Y drops itself.
                    pool.running.shutdown().await;
                    self.wait(&m, why).await?;
                    self.relaunch(pool);
                }
                Ok((i, outcome)) => {
                    pool.done.insert(i, outcome);
                }
                Err(_) => {}
            }
        }
        while let Some(&head) = pool.order.front() {
            let Some(outcome) = pool.done.remove(&head) else {
                break;
            };
            pool.order.pop_front();
            self.small_ended(pool, head, outcome).await?;
        }
        Ok(())
    }

    /// Starts again every small file in the pool that has no result and is not under way.
    fn relaunch(&self, pool: &mut Pool) {
        if !pool.running.is_empty() {
            return;
        }
        let missing: Vec<usize> = pool
            .order
            .iter()
            .copied()
            .filter(|i| !pool.done.contains_key(i))
            .collect();
        for i in missing {
            self.launch(pool, i);
        }
    }

    async fn small_ended(&mut self, pool: &mut Pool, i: usize, outcome: Small) -> Result<(), Stop> {
        match outcome {
            Small::Placed { path, size, mtime } => {
                self.items[i].size = size;
                self.items[i].mtime = Some(mtime);
                self.placed(i, &path).await?;
            }
            Small::Failed(e) => {
                // Counted at the size it had last, as the transfer's bytes are.
                if let Some((size, mtime)) = self.ctx.memo(self.items[i].seq).replanned {
                    self.items[i].size = size;
                    self.items[i].mtime = Some(mtime);
                }
                self.set_item(i, ItemState::Failed, Some(&e), None, false)
                    .await;
            }
            Small::Grew { size, mtime } => {
                self.items[i].size = size;
                self.items[i].mtime = Some(mtime);
                pool.grew.push(i);
            }
            Small::Wait(..) => {}
        }
        Ok(())
    }

    /// `f` on machine `m`'s side as it is now.
    async fn on<T, F, Fut>(&self, m: &MachineId, f: F) -> Result<T, SideError>
    where
        F: FnOnce(Arc<dyn Side>) -> Fut,
        Fut: std::future::Future<Output = Result<T, SideError>>,
    {
        let side = self.ctx.side(m).await?;
        f(side).await
    }

    /// Drops the part of a file that failed, or notes it to be dropped once Y can be reached.
    async fn drop_part(&self, part: &Part) {
        let to = self.ctx.to.clone();
        let dropped = self
            .on(&to, |y| async move {
                y.discard(std::slice::from_ref(part)).await
            })
            .await;
        if dropped.is_err() {
            let _ = db::add_discard(
                &self.ctx.db,
                &to,
                part.id.as_str(),
                &part.dest.to_string_lossy(),
            )
            .await;
        }
    }

    /// Large file `i`: written on from where Y's part ends, checked, and put at its name.
    pub(super) async fn large(&mut self, i: usize) -> Result<(), Stop> {
        self.ctx.delay().await;
        let it = &self.items[i];
        let part = Part {
            id: self.ctx.file_id(it.seq),
            dest: self.dest(i),
        };
        let mut l = Large {
            seq: it.seq,
            part: part.clone(),
            size: it.size,
            mtime: it.mtime,
            k: 0,
            need_len: it.state == ItemState::Started,
            finishing: it.state == ItemState::Finishing,
            sha: None,
            adopt: false,
            // A small file that grew went through a change already.
            memo: self.ctx.memo(it.seq),
            breaks: 0,
            broke_on: None,
            last_len: None,
        };
        if it.state == ItemState::Todo {
            self.set_item(i, ItemState::Started, None, None, true).await;
        }
        self.large = Some(part.clone());
        let result = loop {
            match self.large_round(i, &mut l).await? {
                Step::Again => {}
                Step::Placed(path) => break Ok(path),
                Step::Failed(e) => break Err(e),
            }
        };
        self.items[i].size = l.size;
        self.items[i].mtime = l.mtime;
        match result {
            Ok(path) => {
                self.large = None;
                self.placed(i, &path).await
            }
            Err(e) => {
                // Still the part under way until it is dropped or noted: a cancel meanwhile
                // drops the request, and `cancelled` takes it over.
                self.drop_part(&part).await;
                self.large = None;
                self.set_item(i, ItemState::Failed, Some(&e), None, false)
                    .await;
                Ok(())
            }
        }
    }

    async fn large_round(&mut self, i: usize, l: &mut Large) -> Result<Step, Stop> {
        let (from, to) = (self.ctx.from.clone(), self.ctx.to.clone());
        let src = self.src(i);
        let (id, dest) = (l.part.id.clone(), l.part.dest.clone());
        if !l.finishing {
            if l.need_len {
                let (id, dest) = (&id, dest.as_path());
                match self
                    .on(&to, |y| async move { y.part_length(id, dest).await })
                    .await
                {
                    Ok(len) => {
                        l.k = len;
                        l.need_len = false;
                    }
                    Err(e) => return self.fault(&to, e, l).await,
                }
            }
            if let Some(m) = l.broke_on.take() {
                if l.last_len.is_some_and(|before| l.k > before) {
                    l.breaks = 0;
                    l.memo.since = None;
                } else {
                    l.breaks += 1;
                }
                if l.breaks >= BREAKS {
                    l.breaks = 0;
                    let since = *l.memo.since.get_or_insert_with(Instant::now);
                    self.wait(&m, Why::Broke(BrokeOff { since })).await?;
                    l.need_len = true;
                    return Ok(Step::Again);
                }
            }
            l.last_len = Some(l.k);
            self.shared.inflight.store(l.k, Ordering::SeqCst);
            let (k, at) = (l.k, src.as_path());
            let read = match self.on(&from, |x| async move { x.read(at, k).await }).await {
                Ok(read) => read,
                Err(e) if e.code() == Some(RANGE_NOT_SATISFIABLE) => {
                    return self.changed(i, l, None).await;
                }
                Err(e) => return self.fault(&from, e, l).await,
            };
            if l.adopt {
                l.adopt = false;
                self.replanned(l, read.size, read.mtime).await;
            } else if read.size != l.size || Some(read.mtime) != l.mtime {
                return self.changed(i, l, Some((read.size, read.mtime))).await;
            }
            let fresh = l.k == 0;
            let sha = Arc::new(Mutex::new(Sha256::new()));
            // An empty file is written too: Y puts only a part it has.
            if l.k < l.size || l.size == 0 {
                let broke = Arc::new(AtomicBool::new(false));
                let body = Tap {
                    inner: read.body,
                    sha: fresh.then(|| sha.clone()),
                    shared: self.shared.clone(),
                    broke: broke.clone(),
                };
                let (len, id, dest) = (l.size - l.k, &id, dest.as_path());
                let wrote = self
                    .on(&to, move |y| async move {
                        y.write(id, dest, k, len, Box::pin(body)).await
                    })
                    .await;
                if let Err(e) = wrote {
                    if broke.load(Ordering::SeqCst) {
                        // Y stopped because the file did: it broke off at X.
                        return self
                            .fault(&from, SideError::Interrupted(String::new()), l)
                            .await;
                    }
                    if let SideError::Item {
                        code,
                        length: Some(length),
                        ..
                    } = &e
                        && code == OFFSET_MISMATCH
                    {
                        l.k = *length;
                        l.broke_on = Some(to);
                        return Ok(Step::Again);
                    }
                    return self.fault(&to, e, l).await;
                }
            }
            l.sha = fresh.then(|| {
                let digest = sha.lock().unwrap_or_else(|p| p.into_inner()).clone();
                hex(&digest.finalize())
            });
        }
        if l.sha.is_none() {
            let at = src.as_path();
            match self.on(&from, |x| async move { x.hash(at).await }).await {
                Ok(h) if h.size == l.size && Some(h.mtime) == l.mtime => l.sha = Some(h.sha256),
                Ok(_) => return self.changed(i, l, None).await,
                Err(e) if e.code() == Some(CHANGED) => return self.changed(i, l, None).await,
                Err(e) => return self.fault(&from, e, l).await,
            }
        }
        if !l.finishing {
            l.finishing = true;
            self.set_item(i, ItemState::Finishing, None, None, true)
                .await;
        }
        let it = &self.items[i];
        let f = Finish {
            id,
            dest,
            kind: TransferKind::File,
            size: Some(l.size),
            sha256: l.sha.clone(),
            mtime: l.mtime,
            mode: it.mode,
            target: None,
            conflict: it.answer,
        };
        let f = &f;
        match self.on(&to, |y| async move { y.finish(f).await }).await {
            Ok(path) => Ok(Step::Placed(path)),
            Err(e) if matches!(e.code(), Some(HASH_MISMATCH | PART_MISMATCH)) => {
                if l.memo.resent {
                    return Ok(Step::Failed(e));
                }
                l.memo.resent = true;
                self.again_from_0(i, l).await?;
                Ok(Step::Again)
            }
            Err(e) => self.fault(&to, e, l).await,
        }
    }

    /// A request about a large file failed with `e` on machine `m`.
    async fn fault(&mut self, m: &MachineId, e: SideError, l: &mut Large) -> Result<Step, Stop> {
        match e {
            SideError::Item { .. } => Ok(Step::Failed(e)),
            SideError::Machine(e) => {
                self.wait(m, Why::Machine(e)).await?;
                l.need_len = !l.finishing;
                Ok(Step::Again)
            }
            SideError::Interrupted(_) if l.finishing => {
                // Y's part is whole already: only the breaks count.
                l.breaks += 1;
                if l.breaks >= BREAKS {
                    l.breaks = 0;
                    let since = *l.memo.since.get_or_insert_with(Instant::now);
                    self.wait(m, Why::Broke(BrokeOff { since })).await?;
                }
                Ok(Step::Again)
            }
            SideError::Interrupted(_) => {
                l.broke_on = Some(m.clone());
                l.need_len = true;
                Ok(Step::Again)
            }
        }
    }

    /// The file's plan is `size` and `mtime` now.
    async fn replanned(&mut self, l: &mut Large, size: u64, mtime: i64) {
        l.size = size;
        l.mtime = Some(mtime);
        let _ = db::set_planned(&self.ctx.db, &self.ctx.t, l.seq, size, mtime).await;
    }

    /// The original changed (decision 13): sent again from 0 once, with its new size and time
    /// (`None`: read from it then); a second time it fails.
    async fn changed(
        &mut self,
        i: usize,
        l: &mut Large,
        new: Option<(u64, i64)>,
    ) -> Result<Step, Stop> {
        if l.memo.changed {
            return Ok(Step::Failed(changed_error()));
        }
        l.memo.changed = true;
        match new {
            Some((size, mtime)) => self.replanned(l, size, mtime).await,
            None => l.adopt = true,
        }
        self.again_from_0(i, l).await?;
        Ok(Step::Again)
    }

    /// Drops Y's part and starts the file over.
    async fn again_from_0(&mut self, i: usize, l: &mut Large) -> Result<(), Stop> {
        let to = self.ctx.to.clone();
        let part = l.part.clone();
        let part = &part;
        // The part must be gone before it is written from 0 again; an error of the item is
        // left to the writes after.
        let _ = self
            .must(&to, |y| async move {
                y.discard(std::slice::from_ref(part)).await
            })
            .await?;
        l.restart();
        if self.items[i].state != ItemState::Started {
            self.set_item(i, ItemState::Started, None, None, true).await;
        }
        Ok(())
    }
}
