//! Running one transfer (C3a, I17): every item of its plan, as `transfer_items` holds it, from
//! machine X to machine Y, each end a [`side::Side`] — this machine's ([`local`]) or another's
//! ([`remote`]). Folders are finished once what is in them is done; small files go up to four at
//! a time in one request each, large ones one at a time in parts that a broken connection goes
//! on with; every file is checked by its SHA-256 at Y. The state and numbers of the transfer
//! and of each item are written as it goes, so a transfer can go on from them.

pub(crate) mod db;
mod file;
pub(crate) mod local;
mod moving;
pub(crate) mod remote;
pub(crate) mod side;
pub(crate) mod sides;
pub(crate) mod speed;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use self::db::{ItemRow, ItemState, ItemUpdate, TransferRow};
use self::side::{BrokeOff, Side, SideError, Sides};
use self::speed::Speed;
use super::TransferId;
use super::wait;
use crate::clock::Clock;
use crate::files::transfer::TransferKind;
use crate::files::transfer::target::{FileId, Finish, OnConflict};
use crate::machines::MachineId;
use crate::machines::datalink::{LOCAL, LinkError};
use crate::server::Db;

/// The largest file sent in one request (ADR-39-5).
const SMALL_MAX: u64 = 8 * 1024 * 1024;
/// How many small files are under way at once (ADR-39-5).
const SMALL_AT_ONCE: usize = 4;
/// How many breaks in a row, without the part growing, send a file to wait (detail 6).
const BREAKS: u32 = 3;
/// How often the progress is written and told.
const TICK: Duration = Duration::from_secs(1);

/// What a running transfer tells its caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunEvent {
    Progress,
    /// It waits for a machine (I16): the caller may start the next.
    Waiting,
    /// The machine came back: it goes on once [`RunHandle::resume`] is called.
    Resumed,
    Ended(EndState),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EndState {
    Done,
    Partial,
    Failed,
    Cancelled,
}

impl EndState {
    pub(crate) fn name(self) -> &'static str {
        match self {
            EndState::Done => "done",
            EndState::Partial => "partial",
            EndState::Failed => "failed",
            EndState::Cancelled => "cancelled",
        }
    }
}

pub(crate) struct Runner {
    db: Db,
    sides: Arc<dyn Sides>,
    clock: Arc<dyn Clock>,
    item_delay: Option<Duration>,
    /// Fired when the core stops: every run stops where it is and writes nothing more, so the
    /// next start of the core goes on from what is written.
    gone: CancellationToken,
}

impl Runner {
    pub(crate) fn new(db: Db, sides: Arc<dyn Sides>, clock: Arc<dyn Clock>) -> Runner {
        Runner {
            db,
            sides,
            clock,
            item_delay: None,
            gone: CancellationToken::new(),
        }
    }

    /// Stops every run, now and to come, without writing anything (the core is stopping).
    pub(crate) fn stop_all(&self) {
        self.gone.cancel();
    }

    /// Fired once [`Runner::stop_all`] was called.
    pub(crate) fn gone(&self) -> &CancellationToken {
        &self.gone
    }

    /// Waits this long before each file or link (`TestHooks::transfer_item_delay`).
    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn with_item_delay(mut self, delay: Option<Duration>) -> Runner {
        self.item_delay = delay;
        self
    }

    /// Runs transfer `t` in the background until it ends or `cancel` fires. While a machine
    /// cannot be used it waits for it itself, saying so with [`RunEvent::Waiting`].
    // Only the tests start a transfer until PRD39-S4b's queue does.
    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
    pub(crate) fn start(&self, t: TransferId, cancel: CancellationToken) -> RunHandle {
        let (events, rx) = unbounded_channel();
        let shared = Arc::new(Shared::default());
        let run = Run {
            ctx: Arc::new(Ctx {
                t,
                db: self.db.clone(),
                sides: self.sides.clone(),
                from: MachineId::new(),
                to: MachineId::new(),
                delay: self.item_delay,
                memo: Mutex::default(),
            }),
            clock: self.clock.clone(),
            cancel,
            gone: self.gone.clone(),
            events,
            shared: shared.clone(),
            transfer: None,
            items: Vec::new(),
            pending: Arc::default(),
            flushing: Arc::default(),
            large: None,
        };
        tokio::spawn(run.run());
        RunHandle { events: rx, shared }
    }
}

/// What the caller and the run share.
#[derive(Default)]
struct Shared {
    resume: Notify,
    speed: Mutex<Speed>,
    /// Files and links done with.
    files: AtomicU64,
    /// Bytes of the files done with.
    bytes: AtomicU64,
    /// Bytes of the large file under way that are at Y.
    inflight: AtomicU64,
}

impl Shared {
    fn progress(&self) -> (u64, u64) {
        (
            self.files.load(Ordering::SeqCst),
            self.bytes.load(Ordering::SeqCst) + self.inflight.load(Ordering::SeqCst),
        )
    }

    fn speed(&self) -> std::sync::MutexGuard<'_, Speed> {
        self.speed.lock().unwrap_or_else(|p| p.into_inner())
    }
}

// Read by the tests until PRD39-S4b's queue reads it.
#[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
pub(crate) struct RunHandle {
    /// Progress (at most once a second while running), Waiting, Resumed, then Ended once.
    pub events: UnboundedReceiver<RunEvent>,
    shared: Arc<Shared>,
}

impl RunHandle {
    /// The events, for a caller that reads them apart from the handle; the handle keeps none.
    pub(crate) fn take_events(&mut self) -> UnboundedReceiver<RunEvent> {
        std::mem::replace(&mut self.events, unbounded_channel().1)
    }

    /// After `Resumed`: its turn has come; it goes on running.
    #[cfg_attr(not(feature = "test-hooks"), allow(dead_code))]
    pub(crate) fn resume(&self) {
        self.shared.resume.notify_one();
    }

    /// Bytes a second over the last 10 seconds while running; `None` otherwise or before 2
    /// seconds of it.
    // For PRD39-S4b's I11.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn speed(&self) -> Option<u64> {
        let (_, bytes) = self.shared.progress();
        self.shared.speed().rate(Instant::now(), bytes)
    }
}

/// What the run and its small files share.
struct Ctx {
    t: TransferId,
    db: Db,
    sides: Arc<dyn Sides>,
    from: MachineId,
    to: MachineId,
    delay: Option<Duration>,
    /// What each file went through already, by its `seq` (in memory: a restart may try once
    /// more).
    memo: Mutex<HashMap<u64, Memo>>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Memo {
    /// The original changed once and was sent again.
    changed: bool,
    /// It was sent again once after Y found it wrong.
    resent: bool,
    /// When it first went waiting for breaking off.
    since: Option<Instant>,
    /// Its size and time since it changed, for a try started again after a wait.
    replanned: Option<(u64, i64)>,
}

impl Ctx {
    async fn side(&self, m: &MachineId) -> Result<Arc<dyn Side>, SideError> {
        self.sides.side(m).await
    }

    fn memo(&self, seq: u64) -> Memo {
        let all = self.memo.lock().unwrap_or_else(|p| p.into_inner());
        all.get(&seq).copied().unwrap_or_default()
    }

    fn set_memo(&self, seq: u64, memo: Memo) {
        let mut all = self.memo.lock().unwrap_or_else(|p| p.into_inner());
        all.insert(seq, memo);
    }

    async fn delay(&self) {
        if let Some(delay) = self.delay {
            tokio::time::sleep(delay).await;
        }
    }

    fn file_id(&self, seq: u64) -> FileId {
        FileId::parse(&format!("{}-{seq}", self.t))
            .unwrap_or_else(|| unreachable!("the run checked its id first"))
    }
}

/// Why the run stops before its end.
#[derive(Debug)]
enum Stop {
    Cancelled,
    /// This core is stopping.
    Gone,
}

/// Why a file waits for a machine.
#[derive(Debug, Clone)]
enum Why {
    Machine(LinkError),
    Broke(BrokeOff),
}

struct Run {
    ctx: Arc<Ctx>,
    clock: Arc<dyn Clock>,
    cancel: CancellationToken,
    gone: CancellationToken,
    events: UnboundedSender<RunEvent>,
    shared: Arc<Shared>,
    transfer: Option<TransferRow>,
    items: Vec<ItemRow>,
    /// Item states not written yet: many small files' are written together.
    pending: Arc<Mutex<Vec<ItemUpdate>>>,
    /// Held while pending states are written, so two writes of one item keep their order.
    flushing: Arc<tokio::sync::Mutex<()>>,
    /// The part of the large file under way.
    large: Option<crate::files::transfer::target::Part>,
}

/// `rel` (parts between `/`) under `base`, on a machine whose paths may not be this one's: `/`
/// goes between them, which both Windows and Linux take.
fn under(base: &str, rel: &str, local: bool) -> PathBuf {
    if rel.is_empty() {
        return PathBuf::from(base);
    }
    if local {
        return rel
            .split('/')
            .fold(PathBuf::from(base), |p, part| p.join(part));
    }
    let sep = if base.ends_with('/') || base.ends_with('\\') {
        ""
    } else {
        "/"
    };
    PathBuf::from(format!("{base}{sep}{rel}"))
}

/// The last part of a path from either OS.
fn last_part(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// `rel` with its last part `name`.
fn with_last(rel: &str, name: &str) -> String {
    match rel.rsplit_once('/') {
        Some((parent, _)) => format!("{parent}/{name}"),
        None => name.to_string(),
    }
}

fn error_json(e: &SideError) -> Value {
    match e {
        SideError::Item { code, message, .. } => json!({"code": code, "message": message}),
        SideError::Machine(e) => json!({"code": "FAILED", "message": format!("{e:?}")}),
        SideError::Interrupted(why) => json!({"code": "FAILED", "message": why}),
    }
}

impl Run {
    fn transfer(&self) -> &TransferRow {
        self.transfer
            .as_ref()
            .unwrap_or_else(|| unreachable!("loaded before the items run"))
    }

    fn src(&self, i: usize) -> PathBuf {
        let it = &self.items[i];
        under(&it.top, &it.rel, self.ctx.from == LOCAL)
    }

    fn dest(&self, i: usize) -> PathBuf {
        under(
            &self.transfer().dest,
            &self.items[i].dest_rel,
            self.ctx.to == LOCAL,
        )
    }

    fn send(&self, event: RunEvent) {
        let _ = self.events.send(event);
    }

    async fn run(mut self) {
        if self.gone.is_cancelled() {
            return;
        }
        // Its files' ids are made from it: anything but a ULID gives none.
        if FileId::parse(&format!("{}-0", self.ctx.t)).is_none() {
            return;
        }
        let Ok(Some((transfer, items))) = db::load(&self.ctx.db, &self.ctx.t).await else {
            return;
        };
        {
            let ctx = Arc::get_mut(&mut self.ctx)
                .unwrap_or_else(|| unreachable!("nothing shares it before the run"));
            ctx.from = transfer.from.clone();
            ctx.to = transfer.to.clone();
        }
        self.transfer = Some(transfer);
        self.items = items;
        self.count_done_before();
        if db::set_state(&self.ctx.db, &self.ctx.t, "running", None)
            .await
            .is_err()
        {
            return;
        }
        self.shared
            .speed()
            .start(Instant::now(), self.shared.progress().1);
        let stop_ticker = CancellationToken::new();
        let ticker = self.spawn_ticker(stop_ticker.clone());
        let (cancel, gone) = (self.cancel.clone(), self.gone.clone());
        let outcome = {
            let work = self.work();
            tokio::pin!(work);
            tokio::select! {
                biased;
                _ = gone.cancelled() => Err(Stop::Gone),
                _ = cancel.cancelled() => Err(Stop::Cancelled),
                done = &mut work => done,
            }
        };
        let cancelled = match outcome {
            Ok(()) => false,
            Err(Stop::Cancelled) => true,
            // Nothing more is written, not even the progress once more.
            Err(Stop::Gone) => {
                ticker.abort();
                return;
            }
        };
        stop_ticker.cancel();
        let _ = ticker.await;
        self.shared.speed().stop();
        let end = if cancelled {
            self.cancelled().await;
            EndState::Cancelled
        } else {
            self.end_state()
        };
        self.flush().await;
        let failed = self
            .items
            .iter()
            .filter(|it| it.state == ItemState::Failed)
            .count() as u64;
        let ended = self.clock.now().saturating_mul(1000);
        // Told even when it could not be written: the caller must not wait for it forever.
        let _ = db::end(
            &self.ctx.db,
            &self.ctx.t,
            end.name(),
            ended,
            failed,
            self.shared.progress(),
        )
        .await;
        self.send(RunEvent::Ended(end));
    }

    /// What ends cancelled: the part of the large file under way is dropped (small ones Y drops
    /// itself once their request stops), or noted to be dropped once Y can be reached.
    async fn cancelled(&mut self) {
        let Some(part) = self.large.take() else {
            return;
        };
        let to = self.ctx.to.clone();
        let dropped = match self.ctx.side(&to).await {
            Ok(y) => y.discard(std::slice::from_ref(&part)).await,
            Err(e) => Err(e),
        };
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

    /// The files, links and bytes done with before this run.
    fn count_done_before(&self) {
        let (mut files, mut bytes) = (0, 0);
        for it in &self.items {
            if it.state.counted()
                && matches!(it.kind, Some(TransferKind::File | TransferKind::Link))
            {
                files += 1;
                if it.kind == Some(TransferKind::File) {
                    bytes += it.size;
                }
            }
        }
        self.shared.files.store(files, Ordering::SeqCst);
        self.shared.bytes.store(bytes, Ordering::SeqCst);
    }

    /// Done when nothing failed; failed when no file or link made it; partial otherwise.
    /// Folders count only in a transfer of nothing but folders.
    fn end_state(&self) -> EndState {
        let (mut done, mut failed) = (0, 0);
        let mut folder_failed = false;
        for it in &self.items {
            match (it.kind, it.state) {
                (Some(TransferKind::Dir), ItemState::Failed) => folder_failed = true,
                (Some(TransferKind::Dir), _) => {}
                (_, ItemState::Failed) => failed += 1,
                (_, ItemState::Done) => done += 1,
                _ => {}
            }
        }
        if done + failed == 0 {
            return if folder_failed {
                EndState::Failed
            } else {
                EndState::Done
            };
        }
        match (done, failed) {
            (_, 0) => EndState::Done,
            (0, _) => EndState::Failed,
            _ => EndState::Partial,
        }
    }

    fn spawn_ticker(&self, stop: CancellationToken) -> tokio::task::JoinHandle<()> {
        let (shared, events) = (self.shared.clone(), self.events.clone());
        let (db, t) = (self.ctx.db.clone(), self.ctx.t.clone());
        let (pending, flushing) = (self.pending.clone(), self.flushing.clone());
        tokio::spawn(async move {
            let mut every = tokio::time::interval_at(Instant::now() + TICK, TICK);
            let mut told = shared.progress();
            loop {
                tokio::select! {
                    _ = stop.cancelled() => return,
                    _ = every.tick() => {}
                }
                let now = shared.progress();
                let running = {
                    let mut speed = shared.speed();
                    speed.sample(Instant::now(), now.1);
                    speed.is_running()
                };
                flush(&db, &t, &pending, &flushing, now).await;
                if running && now != told {
                    told = now;
                    let _ = events.send(RunEvent::Progress);
                }
            }
        })
    }

    async fn flush(&self) {
        flush(
            &self.ctx.db,
            &self.ctx.t,
            &self.pending,
            &self.flushing,
            self.shared.progress(),
        )
        .await;
    }

    /// Item `i` is in `state` now (`error` when it failed), written at once with `now`, or with
    /// the next batch.
    async fn set_item(
        &mut self,
        i: usize,
        state: ItemState,
        error: Option<&SideError>,
        saved_as: Option<String>,
        now: bool,
    ) {
        let it = &mut self.items[i];
        let was_counted = it.state.counted();
        it.state = state;
        if state.counted() && !was_counted && it.kind != Some(TransferKind::Dir) {
            self.shared.files.fetch_add(1, Ordering::SeqCst);
            if it.kind == Some(TransferKind::File) {
                self.shared.bytes.fetch_add(it.size, Ordering::SeqCst);
                // Only the large file under way has bytes in flight, and only one is: once it
                // counts whole they would count twice.
                self.shared.inflight.store(0, Ordering::SeqCst);
            }
        }
        let update = ItemUpdate {
            seq: it.seq,
            state,
            error: error.map(error_json),
            saved_as,
        };
        self.pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(update);
        if now {
            self.flush().await;
        }
    }

    /// The transfer's state, after the item states before it.
    async fn set_state(&self, state: &str, wait: Option<&Value>) {
        self.flush().await;
        let _ = db::set_state(&self.ctx.db, &self.ctx.t, state, wait).await;
    }

    /// Waits until machine `m` can be used, saying so; then until it is this transfer's turn
    /// again.
    async fn wait(&mut self, m: &MachineId, why: Why) -> Result<(), Stop> {
        if m == LOCAL && matches!(why, Why::Machine(_)) {
            // This machine itself is never waited for: it fails only while the core stops.
            return Err(Stop::Gone);
        }
        let (reason, broke) = match &why {
            Why::Machine(e) => (wait::reason(m, e), None),
            Why::Broke(b) => (wait::link_reason(m), Some(*b)),
        };
        self.set_state("waiting", Some(&reason)).await;
        self.shared.speed().stop();
        self.send(RunEvent::Waiting);
        if self
            .ctx
            .sides
            .wait(&self.ctx.t, m, &self.cancel, broke)
            .await
            .is_err()
        {
            return Err(Stop::Cancelled);
        }
        self.set_state("queued", None).await;
        self.send(RunEvent::Resumed);
        tokio::select! {
            _ = self.cancel.cancelled() => return Err(Stop::Cancelled),
            _ = self.shared.resume.notified() => {}
        }
        self.set_state("running", None).await;
        self.shared
            .speed()
            .start(Instant::now(), self.shared.progress().1);
        Ok(())
    }

    /// `f` on machine `m`'s side until it gives an answer for the item: waits while `m` cannot
    /// be used or the request keeps breaking off. `Err` inside is the item's own error.
    async fn must<T, F, Fut>(
        &mut self,
        m: &MachineId,
        mut f: F,
    ) -> Result<Result<T, SideError>, Stop>
    where
        F: FnMut(Arc<dyn Side>) -> Fut,
        Fut: std::future::Future<Output = Result<T, SideError>>,
    {
        let mut breaks = 0;
        let mut since = None;
        loop {
            let tried = match self.ctx.side(m).await {
                Ok(side) => f(side).await,
                Err(e) => Err(e),
            };
            match tried {
                Ok(v) => return Ok(Ok(v)),
                Err(e @ SideError::Item { .. }) => return Ok(Err(e)),
                Err(SideError::Machine(e)) => self.wait(m, Why::Machine(e)).await?,
                Err(SideError::Interrupted(_)) => {
                    breaks += 1;
                    if breaks >= BREAKS {
                        breaks = 0;
                        let since = *since.get_or_insert_with(Instant::now);
                        self.wait(m, Why::Broke(BrokeOff { since })).await?;
                    }
                }
            }
        }
    }

    fn contains(&self, d: usize, j: usize) -> bool {
        let (dir, it) = (&self.items[d], &self.items[j]);
        dir.top == it.top
            && j != d
            && (dir.rel.is_empty()
                || it
                    .rel
                    .strip_prefix(dir.rel.as_str())
                    .is_some_and(|rest| rest.starts_with('/')))
    }

    /// Every item in the plan's order; each folder finished once what is in it is done.
    async fn work(&mut self) -> Result<(), Stop> {
        let mut pool = file::Pool::default();
        let mut open: Vec<usize> = Vec::new();
        let mut top: Option<String> = None;
        for i in 0..self.items.len() {
            if top.as_deref() != Some(self.items[i].top.as_str()) {
                self.drain(&mut pool).await?;
                while let Some(d) = open.pop() {
                    self.finish_dir(d).await?;
                }
                if let Some(done) = top.take() {
                    self.close_top(&done).await?;
                }
                top = Some(self.items[i].top.clone());
            }
            while let Some(&d) = open.last() {
                if self.contains(d, i) {
                    break;
                }
                self.drain(&mut pool).await?;
                open.pop();
                self.finish_dir(d).await?;
            }
            let it = &self.items[i];
            if it.state.ended() {
                continue;
            }
            if it.state == ItemState::Placed {
                self.drain(&mut pool).await?;
                self.trash_original(i, true).await?;
                continue;
            }
            match it.kind {
                None => {}
                Some(TransferKind::Dir) => {
                    if it.answer != OnConflict::Fail {
                        self.drain(&mut pool).await?;
                    }
                    if self.open_dir(i).await? {
                        open.push(i);
                    }
                }
                Some(TransferKind::Link) => {
                    self.drain(&mut pool).await?;
                    self.link(i).await?;
                }
                Some(TransferKind::File) => {
                    if it.size <= SMALL_MAX && it.state == ItemState::Todo {
                        self.add_small(&mut pool, i).await?;
                    } else {
                        self.drain(&mut pool).await?;
                        self.large(i).await?;
                    }
                }
            }
        }
        self.drain(&mut pool).await?;
        while let Some(d) = open.pop() {
            self.finish_dir(d).await?;
        }
        if let Some(done) = top {
            self.close_top(&done).await?;
        }
        Ok(())
    }

    fn finish_of(&self, i: usize, kind: TransferKind, conflict: OnConflict) -> Finish {
        let it = &self.items[i];
        Finish {
            id: self.ctx.file_id(it.seq),
            dest: self.dest(i),
            kind,
            size: None,
            sha256: None,
            mtime: it.mtime,
            mode: it.mode,
            target: None,
            conflict,
        }
    }

    /// Where item `i` went, under `dest`, when it is not its `dest_rel`.
    fn saved_as(&self, i: usize, path: &Path) -> Option<String> {
        let path = path.to_string_lossy();
        let it = &self.items[i];
        let name = last_part(&path);
        (name != last_part(&it.dest_rel)).then(|| with_last(&it.dest_rel, name))
    }

    /// A folder about to get what is in it. One whose name is a file's at Y (`replace` or
    /// `keep`) is made first, and what goes in it follows its new name. Whether it was.
    async fn open_dir(&mut self, i: usize) -> Result<bool, Stop> {
        let answer = self.items[i].answer;
        if answer == OnConflict::Fail {
            return Ok(true);
        }
        let f = self.finish_of(i, TransferKind::Dir, answer);
        let to = self.ctx.to.clone();
        let made = self.must(&to, |y| {
            let f = f.clone();
            async move { y.finish(&f).await }
        });
        match made.await? {
            Ok(path) => {
                if let Some(new) = self.saved_as(i, &path) {
                    self.rename_under(i, new).await;
                }
                Ok(true)
            }
            Err(e) => {
                self.set_item(i, ItemState::Failed, Some(&e), None, false)
                    .await;
                Ok(false)
            }
        }
    }

    /// Folder `d` was kept under the name `new` (detail 4): what is under it goes there,
    /// written before any of it is sent, as the same file id must keep its destination.
    async fn rename_under(&mut self, d: usize, new: String) {
        let old = self.items[d].dest_rel.clone();
        let prefix = format!("{old}/");
        let rows: Vec<(usize, String)> = (d + 1..self.items.len())
            .filter(|&j| self.items[j].top == self.items[d].top)
            .filter_map(|j| {
                let rest = self.items[j].dest_rel.strip_prefix(prefix.as_str())?;
                Some((j, format!("{new}/{rest}")))
            })
            .collect();
        let written = db::set_dest_rels(
            &self.ctx.db,
            &self.ctx.t,
            (self.items[d].seq, new),
            rows.iter()
                .map(|(j, rel)| (self.items[*j].seq, rel.clone()))
                .collect(),
        )
        .await;
        if written.is_ok() {
            for (j, rel) in rows {
                self.items[j].dest_rel = rel;
            }
        }
    }

    /// The folder `d` once all in it is done: made or merged, its time and mode set.
    async fn finish_dir(&mut self, d: usize) -> Result<(), Stop> {
        let answer = self.items[d].answer;
        // A folder made first is one by now: this sets its time and mode.
        let conflict = if answer == OnConflict::Fail {
            answer
        } else {
            OnConflict::Fail
        };
        let f = self.finish_of(d, TransferKind::Dir, conflict);
        let to = self.ctx.to.clone();
        let done = self.must(&to, |y| {
            let f = f.clone();
            async move { y.finish(&f).await }
        });
        match done.await? {
            Ok(path) => {
                let saved = self.saved_as(d, &path);
                self.set_item(d, ItemState::Done, None, saved, false).await;
            }
            Err(e) => {
                self.set_item(d, ItemState::Failed, Some(&e), None, false)
                    .await;
            }
        }
        Ok(())
    }

    async fn link(&mut self, i: usize) -> Result<(), Stop> {
        self.ctx.delay().await;
        let mut f = self.finish_of(i, TransferKind::Link, self.items[i].answer);
        f.mtime = None;
        f.mode = None;
        f.target = self.items[i].target.clone();
        let to = self.ctx.to.clone();
        let done = self.must(&to, |y| {
            let f = f.clone();
            async move { y.finish(&f).await }
        });
        match done.await? {
            Ok(path) => self.placed(i, &path).await,
            Err(e) => {
                self.set_item(i, ItemState::Failed, Some(&e), None, false)
                    .await;
                Ok(())
            }
        }
    }

    /// File or link `i` is at Y, at `path`.
    async fn placed(&mut self, i: usize, path: &Path) -> Result<(), Stop> {
        let saved = self.saved_as(i, path);
        if !self.transfer().is_move {
            self.set_item(i, ItemState::Done, None, saved, false).await;
            return Ok(());
        }
        // Written before the original goes: a restart then moves it, and does not send it again.
        self.set_item(i, ItemState::Placed, None, saved, true).await;
        self.trash_original(i, false).await
    }
}

/// Writes the pending item states and `progress` in one transaction.
async fn flush(
    db: &Db,
    t: &str,
    pending: &Mutex<Vec<ItemUpdate>>,
    flushing: &tokio::sync::Mutex<()>,
    progress: (u64, u64),
) {
    let _held = flushing.lock().await;
    let updates = std::mem::take(&mut *pending.lock().unwrap_or_else(|p| p.into_inner()));
    let _ = db::write(db, t, updates, Some(progress)).await;
}

#[cfg(test)]
mod tests;
