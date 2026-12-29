//! Planning a transfer (I11's plan) before it is queued: what machine X has under the paths
//! (I1), the names they get at machine Y and what they meet there (I4), and what the transfers
//! ahead in the queue will have put there by then (decision 8). The plan is kept in memory for
//! [`PLAN_KEPT`] seconds, for the start to write it as it was shown.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use futures_util::StreamExt;
use hub_base::Db;
use hub_base::error::ApiError;
use hub_files::list::Kind;
use hub_files::manage::conflicts::Conflict;
use hub_files::transfer::TransferKind;
use hub_files::transfer::source::{PlanItem, PlanLine, Top};
use hub_files::transfer::target::Incoming;
use hub_machines::machines::datalink::LOCAL;
use hub_machines::machines::{MachineId, MachineState, MachineView};
use serde_json::{Map, Value, json};

use super::run::side::{Side, SideError, Sides};
use crate::errors;

/// How long a plan is kept for its start, in seconds.
pub(crate) const PLAN_KEPT: i64 = 600;
/// The most paths one transfer takes, all batches together (decision 19).
pub(crate) const MAX_PATHS: usize = 1000;
/// The most paths in one plan request (I1).
const PLAN_BATCH: usize = 1000;
/// The most items in one check request (I4).
const CHECK_BATCH: usize = 5000;
/// The largest body of one request to a machine, under the 64 KiB every core takes.
const BATCH_BYTES: usize = 48 * 1024;
/// Room in [`BATCH_BYTES`] for what is around the list in a body.
const ENVELOPE: usize = 64;
/// What a remote core lists under `features` once it takes transfers.
const FILES_TRANSFER: &str = "files-transfer";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Copy,
    Move,
}

impl Op {
    fn parse(raw: &str) -> Option<Op> {
        match raw {
            "copy" => Some(Op::Copy),
            "move" => Some(Op::Move),
            _ => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Op::Copy => "copy",
            Op::Move => "move",
        }
    }
}

/// What planning needs of this core.
pub(crate) struct Env<'a> {
    pub sides: &'a dyn Sides,
    pub db: &'a Db,
    /// This machine's home, for its paths that start with `~`.
    pub home: Option<&'a Path>,
    /// A machine on the list, and whether it is updating now.
    pub machine: &'a (dyn Fn(&MachineId) -> Option<(MachineView, bool)> + Send + Sync),
    pub local_windows: bool,
    pub now: i64,
    /// The 500 for what went wrong in this core (logged).
    pub internal: &'a (dyn Fn(&str, String) -> ApiError + Send + Sync),
}

/// A plan whose paths are still coming (`final: false`).
struct Draft {
    op: Op,
    from: MachineId,
    to: MachineId,
    dest: String,
    paths: Vec<String>,
}

/// One item of a plan as it will be written: under top `top`, put at `dest_rel` under the
/// destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Planned {
    pub top: usize,
    pub rel: String,
    pub kind: Option<TransferKind>,
    pub size: Option<u64>,
    pub mtime: Option<i64>,
    pub mode: Option<u32>,
    pub target: Option<String>,
    pub dest_rel: String,
    /// `{"code", "message"}` when X could not read it: it is written as failed.
    pub error: Option<Value>,
}

impl Planned {
    /// Whether Y is asked about it: it was read, and is not a top that could not be.
    fn sent(&self) -> Option<TransferKind> {
        self.kind.filter(|_| self.error.is_none())
    }
}

/// A plan made in full, waiting for its start.
#[derive(Debug, Clone)]
pub(crate) struct Ready {
    pub op: Op,
    pub from: MachineId,
    pub to: MachineId,
    /// As Y takes it: normalized when Y is this machine.
    pub dest: String,
    pub tops: Vec<Top>,
    pub items: Vec<Planned>,
    pub conflicts: Vec<Conflict>,
    /// The tops of a move whose drive has no trash.
    pub no_trash: Vec<String>,
    /// Each item's name under the destination, and the name it gets there instead.
    pub renamed: Vec<(String, String)>,
}

/// The files and links of `items`, and the bytes of the files.
pub(crate) fn totals<'a>(items: impl Iterator<Item = &'a Planned>) -> (u64, u64) {
    items.fold((0, 0), |(files, bytes), it| match it.kind {
        Some(TransferKind::File) => (files + 1, bytes + it.size.unwrap_or(0)),
        Some(TransferKind::Link) => (files + 1, bytes),
        _ => (files, bytes),
    })
}

impl Ready {
    /// The answer to the last batch of the plan `id`.
    fn answer(&self, id: &str) -> Value {
        let (files, bytes) = totals(self.items.iter());
        let renamed: Vec<Value> = self
            .renamed
            .iter()
            .map(|(from, to)| json!({"from": from, "to": to}))
            .collect();
        let mut answer = json!({
            "plan": id,
            "files": files,
            "bytes": bytes,
            "conflicts": self.conflicts,
            "renamed": renamed,
        });
        if self.op == Op::Move {
            answer["noTrash"] = json!(self.no_trash);
        }
        answer
    }
}

enum Kept {
    Draft(Draft),
    Ready(Arc<Ready>),
}

/// The plans in memory by id, with when each was made.
#[derive(Default)]
pub(crate) struct Plans(Mutex<HashMap<String, (Kept, i64)>>);

impl Plans {
    fn table(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Kept, i64)>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Keeps `kept` as `id`, and forgets the plans no longer kept.
    fn put(&self, id: String, kept: Kept, now: i64) {
        let mut table = self.table();
        table.retain(|_, (_, at)| now < *at + PLAN_KEPT);
        table.insert(id, (kept, now));
    }

    fn take_draft(&self, id: &str, now: i64) -> Option<Draft> {
        let mut table = self.table();
        match table.remove(id) {
            Some((Kept::Draft(d), at)) if now < at + PLAN_KEPT => Some(d),
            Some((ready @ Kept::Ready(_), at)) => {
                table.insert(id.to_string(), (ready, at));
                None
            }
            _ => None,
        }
    }

    /// The made plan `id`, taken once `check` passes it; `404 PLAN_GONE` when there is none.
    pub(crate) fn take_ready(
        &self,
        id: &str,
        now: i64,
        check: impl FnOnce(&Ready) -> Result<(), ApiError>,
    ) -> Result<Arc<Ready>, ApiError> {
        let mut table = self.table();
        let ready = match table.get(id) {
            Some((Kept::Ready(ready), at)) if now < *at + PLAN_KEPT => ready.clone(),
            Some((_, at)) if now >= *at + PLAN_KEPT => {
                table.remove(id);
                return Err(errors::plan_gone());
            }
            _ => return Err(errors::plan_gone()),
        };
        check(&ready)?;
        table.remove(id);
        Ok(ready)
    }

    #[cfg(test)]
    pub(crate) fn put_ready(&self, id: &str, ready: Ready, now: i64) {
        self.put(id.to_string(), Kept::Ready(Arc::new(ready)), now);
    }
}

/// `POST /api/transfers/plan`'s body, one batch: `{"plan": id}` while paths are still to come,
/// the whole answer once they all came.
pub(crate) async fn post(
    env: &Env<'_>,
    plans: &Plans,
    body: &Map<String, Value>,
) -> Result<Value, ApiError> {
    let last = match body.get("final") {
        None => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(ApiError::bad_request("\"final\" must be true or false.")),
    };
    let (id, draft) = match body.get("plan") {
        Some(id) => {
            let id = id
                .as_str()
                .ok_or_else(|| ApiError::bad_request("\"plan\" must be a string."))?;
            let paths = hub_files::trash::string_list(body, "paths")?;
            let mut draft = plans
                .take_draft(id, env.now)
                .ok_or_else(errors::plan_gone)?;
            draft.paths.extend(paths.iter().map(|p| p.to_string()));
            (id.to_string(), draft)
        }
        None => (ulid::Ulid::new().to_string(), first(env, body)?),
    };
    if draft.paths.len() > MAX_PATHS {
        return Err(ApiError::bad_request(format!(
            "At most {MAX_PATHS} items can be transferred at a time."
        )));
    }
    if !last {
        plans.put(id.clone(), Kept::Draft(draft), env.now);
        return Ok(json!({ "plan": id }));
    }
    let ready = make(env, draft).await?;
    let answer = ready.answer(&id);
    plans.put(id, Kept::Ready(Arc::new(ready)), env.now);
    Ok(answer)
}

/// The first batch: where from and to, checked in the order the spec gives.
fn first(env: &Env<'_>, body: &Map<String, Value>) -> Result<Draft, ApiError> {
    let op = hub_base::body::string_field(body, "op")?;
    let from = hub_base::body::string_field(body, "from")?;
    let to = hub_base::body::string_field(body, "to")?;
    let dest = hub_base::body::string_field(body, "dest")?;
    let paths = hub_files::trash::string_list(body, "paths")?;
    let op = Op::parse(op).ok_or_else(|| ApiError::bad_request("\"op\" must be copy or move."))?;
    for m in [from, to] {
        if m != LOCAL && (env.machine)(&m.to_string()).is_none() {
            return Err(ApiError::machine_not_found());
        }
    }
    if from == to {
        return Err(ApiError::bad_request(
            "A transfer goes from one machine to another.",
        ));
    }
    Ok(Draft {
        op,
        from: from.to_string(),
        to: to.to_string(),
        dest: dest.to_string(),
        paths: paths.iter().map(|p| p.to_string()).collect(),
    })
}

/// What a machine on the list answers a plan with when it cannot be used now: offline or
/// updating, a version that does not work with this one, or one without transfers.
pub(crate) fn machine_check(m: &str, view: &MachineView, updating: bool) -> Result<(), ApiError> {
    if updating || view.state != MachineState::Connected {
        return Err(errors::machine_unavailable(m));
    }
    if !view.compatible {
        return Err(errors::machine_incompatible_id(m));
    }
    if !view.features.iter().any(|f| f == FILES_TRANSFER) {
        return Err(errors::machine_outdated(m));
    }
    Ok(())
}

fn usable(env: &Env<'_>, m: &MachineId) -> Result<(), ApiError> {
    if m == LOCAL {
        return Ok(());
    }
    match (env.machine)(m) {
        Some((view, updating)) => machine_check(m, &view, updating),
        None => Err(ApiError::machine_not_found()),
    }
}

/// The code of a machine's answer, with the status this core gives it. A code this core does
/// not know is a failure out there: 424, as the forwarding answers one.
fn item_error(code: &str, message: String) -> ApiError {
    const CODES: &[(&str, StatusCode)] = &[
        ("BAD_REQUEST", StatusCode::BAD_REQUEST),
        ("DIR_NOT_ABSOLUTE", StatusCode::BAD_REQUEST),
        ("DIR_NOT_FOUND", StatusCode::NOT_FOUND),
        ("NOT_A_DIR", StatusCode::BAD_REQUEST),
        ("DIR_UNREADABLE", StatusCode::BAD_REQUEST),
        ("PATH_LOCKED", StatusCode::FORBIDDEN),
        ("ITEM_GONE", StatusCode::NOT_FOUND),
        ("IN_USE", StatusCode::CONFLICT),
        ("PERMISSION_DENIED", StatusCode::BAD_REQUEST),
        ("DISK_FULL", StatusCode::INSUFFICIENT_STORAGE),
        ("PAYLOAD_TOO_LARGE", StatusCode::PAYLOAD_TOO_LARGE),
    ];
    match CODES.iter().find(|(known, _)| *known == code) {
        Some((known, status)) => ApiError::new(*status, known, message),
        None => ApiError::new(StatusCode::FAILED_DEPENDENCY, "FAILED", message),
    }
}

/// What machine `m`'s side failing means for the plan.
fn side_error(m: &str, e: SideError) -> ApiError {
    match e {
        SideError::Item { code, message, .. } => item_error(&code, message),
        SideError::Machine(_) | SideError::Interrupted(_) => errors::machine_unavailable(m),
    }
}

async fn side(env: &Env<'_>, m: &MachineId) -> Result<Arc<dyn Side>, ApiError> {
    env.sides.side(m).await.map_err(|e| side_error(m, e))
}

/// `raw` as this machine's absolute path.
fn absolute(env: &Env<'_>, raw: &str) -> Result<PathBuf, ApiError> {
    let Some(home) = env.home else {
        return Err((env.internal)(
            "plan a transfer",
            hub_platform::NO_HOME_MESSAGE.to_string(),
        ));
    };
    hub_files::normalize_path(raw, home)
        .map_err(|_| ApiError::bad_request(format!("Not an absolute path: {raw}")))
}

/// The length of `s` as a JSON string.
fn json_len(s: &str) -> usize {
    serde_json::to_string(s).map_or(s.len() + 2, |j| j.len())
}

/// `items` in runs of at most `most` whose sizes (each with its comma) add up to at most
/// `bytes`; an item larger than that alone is a run of its own.
fn batches<T>(
    items: &[T],
    most: usize,
    bytes: usize,
    size: impl Fn(&T) -> usize,
) -> Vec<Range<usize>> {
    let mut runs = Vec::new();
    let (mut start, mut used) = (0, 0);
    for (i, item) in items.iter().enumerate() {
        let len = size(item) + 1;
        if i > start && (i - start == most || used + len > bytes) {
            runs.push(start..i);
            (start, used) = (i, 0);
        }
        used += len;
    }
    if start < items.len() {
        runs.push(start..items.len());
    }
    runs
}

/// Machine `m`'s plan of `paths` (I1), batch by batch, as one: every top, then every item with
/// its top's number among all of them.
async fn walk(
    x: &dyn Side,
    m: &MachineId,
    paths: &[PathBuf],
) -> Result<(Vec<Top>, Vec<PlanItem>), ApiError> {
    let (mut tops, mut items) = (Vec::new(), Vec::new());
    let limit = BATCH_BYTES - ENVELOPE;
    for run in batches(paths, PLAN_BATCH, limit, |p| json_len(&p.to_string_lossy())) {
        let base = tops.len();
        let mut lines = x.plan(&paths[run]).await.map_err(|e| side_error(m, e))?;
        let mut ended = false;
        while let Some(line) = lines.next().await {
            match line.map_err(|e| side_error(m, e))? {
                PlanLine::Tops(found) => tops.extend(found),
                PlanLine::Item(mut item) => {
                    item.top += base;
                    items.push(item);
                }
                PlanLine::End { .. } => {
                    ended = true;
                    break;
                }
            }
        }
        // A plan that stops short broke off with the machine.
        if !ended {
            return Err(errors::machine_unavailable(m));
        }
    }
    Ok((tops, items))
}

/// The items to write, top by top in the plan's order, each under its top's name. A top that
/// could not be read is an item of its own, failed.
fn build(tops: &[Top], found: Vec<PlanItem>) -> Vec<Planned> {
    let mut by_top: Vec<Vec<PlanItem>> = vec![Vec::new(); tops.len()];
    for item in found {
        // A top's number past the tops is a broken answer: nothing to put it under.
        if let Some(under) = by_top.get_mut(item.top) {
            under.push(item);
        }
    }
    let mut items = Vec::new();
    for (n, (top, found)) in tops.iter().zip(by_top).enumerate() {
        if let Some(e) = &top.error {
            items.push(Planned {
                top: n,
                rel: String::new(),
                kind: None,
                size: None,
                mtime: None,
                mode: None,
                target: None,
                dest_rel: top.name.clone(),
                error: Some(e.to_json()),
            });
            continue;
        }
        for item in found {
            let dest_rel = if item.rel.is_empty() {
                top.name.clone()
            } else {
                format!("{}/{}", top.name, item.rel)
            };
            items.push(Planned {
                top: n,
                dest_rel,
                kind: item.kind,
                size: item.size,
                mtime: item.mtime,
                mode: item.mode.flatten(),
                target: item.target,
                error: item.error.map(|e| e.to_json()),
                rel: item.rel,
            });
        }
    }
    items
}

/// `rel` is `base` or under it.
fn under(rel: &str, base: &str) -> bool {
    rel.strip_prefix(base)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// `rel` itself and each folder above it.
pub(super) fn and_above(rel: &str) -> impl Iterator<Item = &str> {
    rel.match_indices('/')
        .map(|(at, _)| &rel[..at])
        .chain([rel])
}

/// Adds the conflicts of one check to those of the checks before. Each check counts the
/// folders above its items as coming too, so a conflict on one of them comes back with every
/// batch below it: only the first of a path is kept, and none under a path already in conflict.
fn merge(all: &mut Vec<Conflict>, found: Vec<Conflict>) {
    for c in found {
        if !all.iter().any(|known| under(&c.rel, &known.rel)) {
            all.push(c);
        }
    }
}

fn kind_name(kind: TransferKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// Asks Y the names the items get in `dest` and what they meet there (I4), batch by batch;
/// each item's `dest_rel` becomes its name there. The conflicts, and what got another name.
async fn check(
    y: &dyn Side,
    m: &MachineId,
    dest: &Path,
    items: &mut [Planned],
) -> Result<(Vec<Conflict>, Vec<(String, String)>), ApiError> {
    let asked: Vec<(usize, TransferKind)> = items
        .iter()
        .enumerate()
        .filter_map(|(n, it)| it.sent().map(|kind| (n, kind)))
        .collect();
    let limit = BATCH_BYTES.saturating_sub(ENVELOPE + json_len(&dest.to_string_lossy()));
    let size = |&(n, kind): &(usize, TransferKind)| {
        json!({"rel": items[n].dest_rel, "kind": kind_name(kind)})
            .to_string()
            .len()
    };
    let runs = batches(&asked, CHECK_BATCH, limit, size);
    let (mut conflicts, mut renamed) = (Vec::new(), Vec::new());
    for run in runs {
        let run = &asked[run];
        let incoming: Vec<Incoming> = run
            .iter()
            .map(|&(n, kind)| Incoming {
                rel: items[n].dest_rel.clone(),
                kind,
            })
            .collect();
        let checked = y
            .check(dest, &incoming)
            .await
            .map_err(|e| side_error(m, e))?;
        if checked.items.len() != incoming.len() {
            return Err(errors::machine_unavailable(m));
        }
        for (&(n, _), c) in run.iter().zip(checked.items) {
            if c.target != items[n].dest_rel {
                let old = std::mem::replace(&mut items[n].dest_rel, c.target);
                renamed.push((old, items[n].dest_rel.clone()));
            }
        }
        merge(&mut conflicts, checked.conflicts);
    }
    Ok((conflicts, renamed))
}

/// `rel` under `dest` as paths are compared on Y: without case on Windows.
fn path_key(dest: &str, rel: &str, windows: bool) -> String {
    let joined = format!("{}/{rel}", dest.trim_end_matches(['/', '\\']));
    if windows {
        joined.replace('/', "\\").to_lowercase()
    } else {
        joined
    }
}

/// Every path the transfers to `to` not ended yet will have put there, whether it is a folder.
async fn ahead(
    env: &Env<'_>,
    to: &MachineId,
    windows: bool,
) -> Result<HashMap<String, bool>, ApiError> {
    let to = to.clone();
    let rows: Vec<(String, String, Option<String>)> = env
        .db
        .call(move |c| {
            let mut stmt = c.prepare(
                "SELECT t.dest, i.dest_rel, i.kind
                 FROM transfer_items i JOIN transfers t ON t.id = i.transfer
                 WHERE t.state IN ('queued', 'running', 'waiting') AND t.to_machine = ?1
                       AND i.state NOT IN ('done', 'failed')",
            )?;
            stmt.query_map([to], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect()
        })
        .await
        .map_err(|e| (env.internal)("read the transfers ahead", e))?;
    Ok(rows
        .into_iter()
        .map(|(dest, rel, kind)| {
            (
                path_key(&dest, &rel, windows),
                kind.as_deref() == Some("dir"),
            )
        })
        .collect())
}

/// The conflicts with what the transfers ahead will have put in `dest` (decision 8), added to
/// Y's: a path one of them puts there, unless both are folders, which merge. Nothing under a
/// path already in conflict is compared.
fn add_ahead(
    ahead: &HashMap<String, bool>,
    dest: &str,
    windows: bool,
    items: &[Planned],
    mut conflicts: Vec<Conflict>,
) -> Vec<Conflict> {
    if ahead.is_empty() {
        return conflicts;
    }
    let mut taken: HashSet<String> = conflicts.iter().map(|c| c.rel.clone()).collect();
    for it in items {
        let Some(kind) = it.sent() else { continue };
        let rel = it.dest_rel.as_str();
        if and_above(rel).any(|p| taken.contains(p)) {
            continue;
        }
        let Some(&existing_dir) = ahead.get(&path_key(dest, rel, windows)) else {
            continue;
        };
        let incoming_dir = kind == TransferKind::Dir;
        if existing_dir && incoming_dir {
            continue;
        }
        let as_kind = |dir: bool| if dir { Kind::Dir } else { Kind::File };
        conflicts.push(Conflict {
            rel: rel.to_string(),
            existing: as_kind(existing_dir),
            incoming: as_kind(incoming_dir),
        });
        taken.insert(rel.to_string());
    }
    conflicts
}

/// Whether Y compares paths as Windows does.
fn windows(env: &Env<'_>, m: &MachineId) -> bool {
    if m == LOCAL {
        return env.local_windows;
    }
    (env.machine)(m).is_some_and(|(view, _)| view.os == "windows")
}

/// The whole plan once all its paths came.
async fn make(env: &Env<'_>, d: Draft) -> Result<Ready, ApiError> {
    if d.paths.is_empty() {
        return Err(ApiError::bad_request("There is nothing to transfer."));
    }
    usable(env, &d.from)?;
    usable(env, &d.to)?;
    let x = side(env, &d.from).await?;
    let y = side(env, &d.to).await?;
    // This machine's own functions take only normalized paths; another machine's routes
    // normalize what they get themselves.
    let paths: Vec<PathBuf> = if d.from == LOCAL {
        d.paths
            .iter()
            .map(|p| absolute(env, p))
            .collect::<Result<_, _>>()?
    } else {
        d.paths.iter().map(PathBuf::from).collect()
    };
    let dest = if d.to == LOCAL {
        absolute(env, &d.dest)?.to_string_lossy().into_owned()
    } else {
        d.dest
    };
    let (tops, found) = walk(&*x, &d.from, &paths).await?;
    let mut items = build(&tops, found);
    let (conflicts, renamed) = check(&*y, &d.to, Path::new(&dest), &mut items).await?;
    let windows = windows(env, &d.to);
    let ahead = ahead(env, &d.to, windows).await?;
    let conflicts = add_ahead(&ahead, &dest, windows, &items, conflicts);
    let no_trash = match d.op {
        Op::Move => tops
            .iter()
            .filter(|t| t.error.is_none() && t.trash == Some(false))
            .map(|t| t.path.clone())
            .collect(),
        Op::Copy => Vec::new(),
    };
    Ok(Ready {
        op: d.op,
        from: d.from,
        to: d.to,
        dest,
        tops,
        items,
        conflicts,
        no_trash,
        renamed,
    })
}

#[cfg(test)]
mod tests;
