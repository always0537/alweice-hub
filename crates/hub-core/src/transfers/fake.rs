//! A fake pair of machines for the transfers' tests: X ("local") holds files in memory, Y ("m1")
//! keeps parts and placed files the way the target does. Every call is noted in order, and a
//! test's hook can answer any of them instead. Any machine id gets the same fake; a hook on
//! `side <id>` makes one unusable. A plan (I1) and a check (I4) answer what the test scripted.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::body::Bytes;
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use tokio::sync::{Notify, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::files::transfer::source::{Hashed, PlanLine, open_read};
use crate::files::transfer::target::{Checked, FileId, Finish, Incoming, Part};
use crate::machines::MachineId;
use crate::transfers::TransferId;
use crate::transfers::run::side::{
    BrokeOff, ByteStream, PlanStream, ReadStream, Side, SideError, Sides,
};
use crate::transfers::wait::Cancelled;

pub(crate) const X: &str = "local";
pub(crate) const Y: &str = "m1";

/// The bytes and times a file is to have, one after the other.
pub(crate) type Changes = Arc<Mutex<VecDeque<(Vec<u8>, i64)>>>;

/// What a hook answers a call with instead.
#[derive(Clone)]
pub(crate) enum Act {
    Fail(SideError),
    /// A read whose body stops with an error after this many bytes.
    Short(u64),
    /// A read whose body waits this long before each MiB.
    Slow(Duration),
    /// A read that says this size and time.
    Headers(u64, i64),
    /// The call waits for a permit of this first.
    Hold(Arc<Semaphore>),
    /// A read of the real file at `path` as the source reads it. Once the first
    /// piece of it was read, the file is written over with the next of `changes`, if one is left.
    Real {
        path: PathBuf,
        changes: Changes,
    },
    /// A finish that answers this path.
    Placed(String),
}

/// Writes `data` over the file at `path`, last modified at `mtime` (milliseconds).
pub(crate) fn write_real(path: &Path, data: &[u8], mtime: i64) {
    std::fs::write(path, data).unwrap();
    let at = std::time::UNIX_EPOCH + Duration::from_millis(mtime as u64);
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(at)
        .unwrap();
}

type Hook = Box<dyn FnMut(&str) -> Option<Act> + Send>;

/// The lines a plan answers for the paths asked, or its error.
pub(crate) type PlanFn =
    Box<dyn FnMut(&[PathBuf]) -> Result<Vec<Result<PlanLine, SideError>>, SideError> + Send>;

/// What a check answers for the folder and items asked.
pub(crate) type CheckFn = Box<dyn FnMut(&Path, &[Incoming]) -> Result<Checked, SideError> + Send>;

pub(crate) fn key(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn seq_of(id: &FileId) -> String {
    id.as_str()
        .rsplit('-')
        .next()
        .unwrap_or_default()
        .to_string()
}

pub(crate) fn sha_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(crate) struct Fake {
    log: Mutex<Vec<String>>,
    /// X's files: path → (bytes, mtime).
    pub x: Mutex<HashMap<String, (Vec<u8>, i64)>>,
    /// Y's parts by file seq.
    pub parts: Mutex<HashMap<String, Vec<u8>>>,
    /// Where each file seq was put at Y.
    placed: Mutex<HashMap<String, String>>,
    /// Y's files: path → bytes.
    pub y: Mutex<HashMap<String, Vec<u8>>>,
    hook: Mutex<Hook>,
    busy: Mutex<HashMap<String, u32>>,
    overlap: AtomicBool,
    small_now: AtomicUsize,
    pub small_max: AtomicUsize,
    /// What `wait` waits for before it answers; `None`: it answers at once.
    pub wait_gate: Mutex<Option<Arc<Notify>>>,
    /// The machines being connected as the core starts, each fired once that is over.
    pub first_tries: Mutex<HashMap<String, CancellationToken>>,
    /// The `broke` of each wait, in order.
    pub waits: Mutex<Vec<(String, Option<BrokeOff>)>>,
    plan_with: Mutex<Option<PlanFn>>,
    check_with: Mutex<Option<CheckFn>>,
    /// The paths of each plan asked for, in order.
    pub plans: Mutex<Vec<Vec<PathBuf>>>,
    /// The folder and items of each check asked for, in order.
    pub checks: Mutex<Vec<(PathBuf, Vec<Incoming>)>>,
}

/// One request about a file id under way.
struct Busy<'a> {
    fake: &'a Fake,
    id: String,
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        let mut busy = self.fake.busy.lock().unwrap();
        if let Some(n) = busy.get_mut(&self.id) {
            *n -= 1;
        }
    }
}

struct Small<'a>(&'a Fake);

impl Drop for Small<'_> {
    fn drop(&mut self) {
        self.0.small_now.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Fake {
    pub(crate) fn new() -> Arc<Fake> {
        Arc::new(Fake {
            log: Mutex::default(),
            x: Mutex::default(),
            parts: Mutex::default(),
            placed: Mutex::default(),
            y: Mutex::default(),
            hook: Mutex::new(Box::new(|_| None)),
            busy: Mutex::default(),
            overlap: AtomicBool::new(false),
            small_now: AtomicUsize::new(0),
            small_max: AtomicUsize::new(0),
            wait_gate: Mutex::default(),
            first_tries: Mutex::default(),
            waits: Mutex::default(),
            plan_with: Mutex::default(),
            check_with: Mutex::default(),
            plans: Mutex::default(),
            checks: Mutex::default(),
        })
    }

    /// Plans answer with `f` from now on; without it they fail.
    pub(crate) fn on_plan(
        &self,
        f: impl FnMut(&[PathBuf]) -> Result<Vec<Result<PlanLine, SideError>>, SideError>
        + Send
        + 'static,
    ) {
        *self.plan_with.lock().unwrap() = Some(Box::new(f));
    }

    /// Checks answer with `f` from now on; without it they fail.
    pub(crate) fn on_check(
        &self,
        f: impl FnMut(&Path, &[Incoming]) -> Result<Checked, SideError> + Send + 'static,
    ) {
        *self.check_with.lock().unwrap() = Some(Box::new(f));
    }

    pub(crate) fn hook(&self, hook: impl FnMut(&str) -> Option<Act> + Send + 'static) {
        *self.hook.lock().unwrap() = Box::new(hook);
    }

    pub(crate) fn add_x(&self, path: &str, data: Vec<u8>, mtime: i64) {
        self.x
            .lock()
            .unwrap()
            .insert(path.to_string(), (data, mtime));
    }

    /// Every call but `side`, in order.
    pub(crate) fn calls(&self) -> Vec<String> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|c| !c.starts_with("side "))
            .cloned()
            .collect()
    }

    /// Every call, `side` too.
    pub(crate) fn all_calls(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    /// No two requests about one file id were under way at once.
    pub(crate) fn assert_no_overlap(&self) {
        assert!(!self.overlap.load(Ordering::SeqCst), "two requests at once");
    }

    fn note(&self, line: &str) -> Option<Act> {
        self.log.lock().unwrap().push(line.to_string());
        (self.hook.lock().unwrap())(line)
    }

    fn busy(&self, id: &FileId) -> Busy<'_> {
        let id = seq_of(id);
        let mut busy = self.busy.lock().unwrap();
        let n = busy.entry(id.clone()).or_default();
        if *n > 0 {
            self.overlap.store(true, Ordering::SeqCst);
        }
        *n += 1;
        Busy { fake: self, id }
    }

    /// Fails or holds the call as `act` says.
    async fn obey(act: &Option<Act>) -> Result<(), SideError> {
        match act {
            Some(Act::Fail(e)) => Err(e.clone()),
            Some(Act::Hold(sem)) => {
                sem.acquire().await.unwrap().forget();
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn place(&self, seq: &str, dest: &Path, data: Vec<u8>) -> PathBuf {
        self.y.lock().unwrap().insert(key(dest), data);
        self.placed
            .lock()
            .unwrap()
            .insert(seq.to_string(), key(dest));
        dest.to_path_buf()
    }
}

#[async_trait]
impl Side for Fake {
    async fn plan(&self, paths: &[PathBuf]) -> Result<PlanStream, SideError> {
        self.plans.lock().unwrap().push(paths.to_vec());
        let lines = match self.plan_with.lock().unwrap().as_mut() {
            Some(f) => f(paths)?,
            None => return Err(SideError::item("FAILED", "no plan here")),
        };
        Ok(Box::pin(futures_util::stream::iter(lines)))
    }

    async fn read(&self, path: &Path, offset: u64) -> Result<ReadStream, SideError> {
        let act = self.note(&format!("read {}@{offset}", key(path)));
        Fake::obey(&act).await?;
        if let Some(Act::Real { path, changes }) = act {
            let reading = open_read(&path, offset).await?;
            let mut first = true;
            let body = reading.body.inspect(move |_| {
                if std::mem::take(&mut first)
                    && let Some((data, mtime)) = changes.lock().unwrap().pop_front()
                {
                    write_real(&path, &data, mtime);
                }
            });
            return Ok(ReadStream {
                size: reading.size,
                mtime: reading.mtime,
                body: Box::pin(body),
            });
        }
        let Some((data, mtime)) = self.x.lock().unwrap().get(&key(path)).cloned() else {
            return Err(SideError::item("ITEM_GONE", "gone"));
        };
        let len = data.len() as u64;
        if offset > len {
            return Err(SideError::item("RANGE_NOT_SATISFIABLE", "short"));
        }
        let (size, mtime) = match act {
            Some(Act::Headers(size, mtime)) => (size, mtime),
            _ => (len, mtime),
        };
        let rest = data[offset as usize..].to_vec();
        let cut = match act {
            Some(Act::Short(n)) => Some(n as usize),
            _ => None,
        };
        let send = cut.map_or(rest.len(), |n| n.min(rest.len()));
        let mut chunks: Vec<std::io::Result<Bytes>> = rest[..send]
            .chunks(1024 * 1024)
            .map(|c| Ok(Bytes::copy_from_slice(c)))
            .collect();
        if cut.is_some() {
            chunks.push(Err(std::io::Error::other("broke off")));
        }
        let wait = match act {
            Some(Act::Slow(wait)) => Some(wait),
            _ => None,
        };
        let body: ByteStream = Box::pin(futures_util::stream::iter(chunks).then(
            move |chunk| async move {
                if let Some(wait) = wait {
                    tokio::time::sleep(wait).await;
                }
                chunk
            },
        ));
        Ok(ReadStream { size, mtime, body })
    }

    async fn hash(&self, path: &Path) -> Result<Hashed, SideError> {
        let act = self.note(&format!("hash {}", key(path)));
        Fake::obey(&act).await?;
        let Some((data, mtime)) = self.x.lock().unwrap().get(&key(path)).cloned() else {
            return Err(SideError::item("ITEM_GONE", "gone"));
        };
        Ok(Hashed {
            sha256: sha_hex(&data),
            size: data.len() as u64,
            mtime,
        })
    }

    async fn trash(
        &self,
        _top: &Path,
        rel: &str,
        entry: Option<&str>,
        forever: bool,
    ) -> Result<Option<String>, SideError> {
        let act = self.note(&format!("trash {rel:?} entry={entry:?} forever={forever}"));
        Fake::obey(&act).await?;
        Ok((!forever).then(|| entry.unwrap_or("E1").to_string()))
    }

    async fn check(&self, dest: &Path, items: &[Incoming]) -> Result<Checked, SideError> {
        self.checks
            .lock()
            .unwrap()
            .push((dest.to_path_buf(), items.to_vec()));
        match self.check_with.lock().unwrap().as_mut() {
            Some(f) => f(dest, items),
            None => Err(SideError::item("FAILED", "no check here")),
        }
    }

    async fn part_length(&self, id: &FileId, _dest: &Path) -> Result<u64, SideError> {
        let _busy = self.busy(id);
        let act = self.note(&format!("part_length {}", seq_of(id)));
        Fake::obey(&act).await?;
        Ok(self
            .parts
            .lock()
            .unwrap()
            .get(&seq_of(id))
            .map_or(0, |p| p.len() as u64))
    }

    async fn write(
        &self,
        id: &FileId,
        _dest: &Path,
        offset: u64,
        len: u64,
        mut body: ByteStream,
    ) -> Result<(), SideError> {
        let _busy = self.busy(id);
        let seq = seq_of(id);
        let act = self.note(&format!("write {seq}@{offset}"));
        Fake::obey(&act).await?;
        let have = self
            .parts
            .lock()
            .unwrap()
            .get(&seq)
            .map_or(0, |p| p.len() as u64);
        if have != offset {
            return Err(SideError::Item {
                code: "OFFSET_MISMATCH".into(),
                message: format!("The part is {have} bytes long."),
                length: Some(have),
            });
        }
        // Opened as the target opens it, so an empty write leaves an empty part.
        self.parts.lock().unwrap().entry(seq.clone()).or_default();
        let mut got = 0u64;
        // As over HTTP, nothing is asked of the body once `len` bytes came.
        while got < len {
            let Some(chunk) = body.next().await else {
                break;
            };
            match chunk {
                Ok(c) => {
                    got += c.len() as u64;
                    self.parts
                        .lock()
                        .unwrap()
                        .entry(seq.clone())
                        .or_default()
                        .extend_from_slice(&c);
                }
                Err(e) => return Err(SideError::Interrupted(e.to_string())),
            }
        }
        if got < len {
            return Err(SideError::Interrupted("short".into()));
        }
        Ok(())
    }

    async fn finish(&self, f: &Finish) -> Result<PathBuf, SideError> {
        let _busy = self.busy(&f.id);
        let seq = seq_of(&f.id);
        let kind = serde_json::to_value(f.kind).unwrap();
        let act = self.note(&format!("finish {seq} {}", kind.as_str().unwrap()));
        Fake::obey(&act).await?;
        if let Some(Act::Placed(path)) = act {
            self.placed.lock().unwrap().insert(seq, path.clone());
            return Ok(PathBuf::from(path));
        }
        if let Some(path) = self.placed.lock().unwrap().get(&seq) {
            return Ok(PathBuf::from(path));
        }
        if f.kind != crate::files::transfer::TransferKind::File {
            return Ok(f.dest.clone());
        }
        let part = self.parts.lock().unwrap().get(&seq).cloned();
        let Some(part) = part.filter(|p| Some(p.len() as u64) == f.size) else {
            return Err(SideError::item("PART_MISMATCH", "no part"));
        };
        if Some(sha_hex(&part)) != f.sha256 {
            self.parts.lock().unwrap().remove(&seq);
            return Err(SideError::item("HASH_MISMATCH", "wrong"));
        }
        self.parts.lock().unwrap().remove(&seq);
        Ok(self.place(&seq, &f.dest, part))
    }

    async fn put_small(&self, f: &Finish, body: Bytes) -> Result<PathBuf, SideError> {
        let _busy = self.busy(&f.id);
        let seq = seq_of(&f.id);
        let now = self.small_now.fetch_add(1, Ordering::SeqCst) + 1;
        let _small = Small(self);
        self.small_max.fetch_max(now, Ordering::SeqCst);
        let act = self.note(&format!("put_small {seq}"));
        Fake::obey(&act).await?;
        self.log
            .lock()
            .unwrap()
            .push(format!("put_small {seq} end"));
        if let Some(path) = self.placed.lock().unwrap().get(&seq) {
            return Ok(PathBuf::from(path));
        }
        if Some(sha_hex(&body)) != f.sha256 {
            return Err(SideError::item("HASH_MISMATCH", "wrong"));
        }
        Ok(self.place(&seq, &f.dest, body.to_vec()))
    }

    async fn discard(&self, parts: &[Part]) -> Result<(), SideError> {
        let _busy: Vec<Busy<'_>> = parts.iter().map(|p| self.busy(&p.id)).collect();
        let seqs: Vec<String> = parts.iter().map(|p| seq_of(&p.id)).collect();
        let act = self.note(&format!("discard {}", seqs.join(",")));
        Fake::obey(&act).await?;
        for seq in seqs {
            self.parts.lock().unwrap().remove(&seq);
            self.placed.lock().unwrap().remove(&seq);
        }
        Ok(())
    }
}

/// Both machines are the one fake.
pub(crate) struct FakeSides(pub Arc<Fake>);

#[async_trait]
impl Sides for FakeSides {
    async fn side(&self, m: &MachineId) -> Result<Arc<dyn Side>, SideError> {
        let act = self.0.note(&format!("side {m}"));
        Fake::obey(&act).await?;
        Ok(self.0.clone())
    }

    async fn first_try_over(&self, m: &MachineId) {
        let over = self.0.first_tries.lock().unwrap().get(m).cloned();
        if let Some(over) = over {
            over.cancelled().await;
        }
    }

    async fn wait(
        &self,
        _t: &TransferId,
        m: &MachineId,
        cancel: &CancellationToken,
        broke: Option<BrokeOff>,
    ) -> Result<Arc<dyn Side>, Cancelled> {
        self.0.note(&format!("wait {m} broke={}", broke.is_some()));
        self.0.waits.lock().unwrap().push((m.clone(), broke));
        // Time goes on while it waits, so a later wait starts at another moment.
        tokio::time::sleep(Duration::from_secs(1)).await;
        let gate = self.0.wait_gate.lock().unwrap().clone();
        if let Some(gate) = gate {
            tokio::select! {
                _ = cancel.cancelled() => return Err(Cancelled),
                _ = gate.notified() => {}
            }
        }
        if cancel.is_cancelled() {
            return Err(Cancelled);
        }
        Ok(self.0.clone())
    }
}
