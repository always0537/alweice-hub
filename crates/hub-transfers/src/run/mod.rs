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

use hub_base::Db;
use hub_base::clock::Clock;
use hub_files::transfer::TransferKind;
use hub_files::transfer::target::{FileId, Finish, OnConflict};
use hub_machines::machines::MachineId;
use hub_machines::machines::datalink::{LOCAL, LinkError};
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

const SMALL_MAX: u64 = 8 * 1024 * 1024;
const SMALL_AT_ONCE: usize = 4;
const BREAKS: u32 = 3;
const TICK: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunEvent {
    Progress,
    Waiting,
    Resumed,
    Running,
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

    pub(crate) fn stop_all(&self) {
        self.gone.cancel();
    }

    pub(crate) fn gone(&self) -> &CancellationToken {
        &self.gone
    }

    pub(crate) fn with_item_delay(mut self, delay: Option<Duration>) -> Runner {
        self.item_delay = delay;
        self
    }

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

#[derive(Default)]
struct Shared {
    resume: Notify,
    speed: Mutex<Speed>,
    files: AtomicU64,
    bytes: AtomicU64,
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

pub(crate) struct RunHandle {
    pub events: UnboundedReceiver<RunEvent>,
    shared: Arc<Shared>,
}

impl RunHandle {
    pub(crate) fn take_events(&mut self) -> UnboundedReceiver<RunEvent> {
        std::mem::replace(&mut self.events, unbounded_channel().1)
    }

    pub(crate) fn resume(&self) {
        self.shared.resume.notify_one();
    }

    pub(crate) fn speed(&self) -> Option<u64> {
        let (_, bytes) = self.shared.progress();
        self.shared.speed().rate(Instant::now(), bytes)
    }
}

struct Ctx {
    t: TransferId,
    db: Db,
    sides: Arc<dyn Sides>,
    from: MachineId,
    to: MachineId,
    delay: Option<Duration>,
    memo: Mutex<HashMap<u64, Memo>>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Memo {
    changed: bool,
    resent: bool,
    since: Option<Instant>,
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

#[derive(Debug)]
enum Stop {
    Cancelled,
    Gone,
}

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
    pending: Arc<Mutex<Vec<ItemUpdate>>>,
    flushing: Arc<tokio::sync::Mutex<()>>,
    large: Option<hub_files::transfer::target::Part>,
}

/// The machine's paths may not be this one's: both Windows and Linux take `/`.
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

fn last_part(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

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
        tokio::select! {
            _ = self.gone.cancelled() => return,
            _ = self.cancel.cancelled() => {}
            _ = self.first_tries_over() => {}
        }
        if db::set_state(&self.ctx.db, &self.ctx.t, "running", None)
            .await
            .is_err()
        {
            return;
        }
        self.send(RunEvent::Running);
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
        let ended = self.clock.now().saturating_mul(1000);
        let _ = db::end(
            &self.ctx.db,
            &self.ctx.t,
            end.name(),
            ended,
            self.failed(),
            self.shared.progress(),
        )
        .await;
        self.send(RunEvent::Ended(end));
    }

    async fn first_tries_over(&self) {
        for m in [&self.ctx.from, &self.ctx.to] {
            self.ctx.sides.first_try_over(m).await;
        }
    }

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

    fn failed(&self) -> u64 {
        self.items
            .iter()
            .filter(|it| it.state == ItemState::Failed)
            .count() as u64
    }

    fn end_state(&self) -> EndState {
        let any_done = self.items.iter().any(|it| it.state == ItemState::Done);
        match (any_done, self.failed()) {
            (_, 0) => EndState::Done,
            (true, _) => EndState::Partial,
            (false, _) => EndState::Failed,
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

    async fn set_state(&self, state: &str, wait: Option<&Value>) {
        self.flush().await;
        let _ = db::set_state(&self.ctx.db, &self.ctx.t, state, wait).await;
    }

    async fn wait(&mut self, m: &MachineId, why: Why) -> Result<(), Stop> {
        if m == LOCAL && matches!(why, Why::Machine(_)) {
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
        self.send(RunEvent::Running);
        self.shared
            .speed()
            .start(Instant::now(), self.shared.progress().1);
        Ok(())
    }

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

    fn saved_as(&self, i: usize, path: &Path) -> Option<String> {
        let path = path.to_string_lossy();
        let it = &self.items[i];
        let name = last_part(&path);
        (name != last_part(&it.dest_rel)).then(|| with_last(&it.dest_rel, name))
    }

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

    async fn finish_dir(&mut self, d: usize) -> Result<(), Stop> {
        let answer = self.items[d].answer;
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

    async fn placed(&mut self, i: usize, path: &Path) -> Result<(), Stop> {
        let saved = self.saved_as(i, path);
        if !self.transfer().is_move {
            self.set_item(i, ItemState::Done, None, saved, false).await;
            return Ok(());
        }
        self.set_item(i, ItemState::Placed, None, saved, true).await;
        self.trash_original(i, false).await
    }
}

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
