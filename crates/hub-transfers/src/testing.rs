//! What the tests of this crate and of those that use it share.

use std::path::PathBuf;
use std::time::Duration;

use futures_util::StreamExt;
#[cfg(any(test, feature = "testing"))]
use hub_base::{PartEnv, store::Migration};
use hub_files::transfer::source::PlanLine;
use tokio::sync::broadcast::error::RecvError;

use crate::queue::TransferNotice;
use crate::state::TransfersInner;

/// The upgrades a database needs for this part and those it is made with.
#[cfg(any(test, feature = "testing"))]
pub fn migrations() -> Vec<Migration> {
    [
        hub_base::store::MIGRATIONS,
        hub_files::MIGRATIONS,
        hub_machines::MIGRATIONS,
        crate::MIGRATIONS,
    ]
    .concat()
}

#[cfg(any(test, feature = "testing"))]
impl crate::Deps {
    /// The files and the machines of `env`, made for tests too. Their routes are not served and
    /// nothing stops them.
    pub async fn for_test(env: &PartEnv) -> crate::Deps {
        let files = hub_files::Deps::for_test(env);
        let files = hub_files::assemble(env, files, Default::default());
        let machines = hub_machines::Deps::for_test(env);
        let machines = hub_machines::assemble(env, machines, Default::default());
        let files = files.await.unwrap_or_else(|e| panic!("{e}")).state;
        let machines = machines.await.unwrap_or_else(|e| panic!("{e}")).state;
        crate::Deps {
            files,
            machines: (*machines.machines).clone(),
            datalinks: machines.datalinks,
            push: machines.push,
        }
    }
}

/// A transfer between two real cores without the routes: plans `paths` on `from` (one batch), writes the transfer to `dest` on `to` with every item
/// under its own name and the answer `fail`, and queues it: how it ended, or why it did not run.
pub async fn run(
    state: &TransfersInner,
    op: &str,
    from: &str,
    paths: Vec<String>,
    to: &str,
    dest: &str,
    no_trash: Option<&str>,
) -> String {
    let x = match state.transfers.sides().side(&from.to_string()).await {
        Ok(x) => x,
        Err(e) => return format!("{e:?}"),
    };
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let mut lines = match x.plan(&paths).await {
        Ok(lines) => lines,
        Err(e) => return format!("{e:?}"),
    };
    let (mut tops, mut items, mut end) = (Vec::new(), Vec::new(), None);
    while let Some(line) = lines.next().await {
        match line {
            Ok(PlanLine::Tops(t)) => tops = t,
            Ok(PlanLine::Item(item)) => items.push(item),
            Ok(PlanLine::End { files, bytes }) => end = Some((files, bytes)),
            Err(e) => return format!("{e:?}"),
        }
    }
    let Some((files, bytes)) = end else {
        return "the plan stopped".to_string();
    };
    let id = ulid::Ulid::new().to_string();
    let at = state.clock.now().saturating_mul(1000);
    let (t, op, from, to, dest) = (
        id.clone(),
        op.to_string(),
        from.to_string(),
        to.to_string(),
        dest.to_string(),
    );
    let no_trash = no_trash.filter(|_| op == "move").map(str::to_string);
    let written = state
        .db
        .call(move |c| {
            let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let seq: i64 =
                tx.query_row("SELECT COALESCE(MAX(seq) + 1, 0) FROM transfers", [], |r| {
                    r.get(0)
                })?;
            let name = tops.first().map(|t| t.name.clone()).unwrap_or_default();
            tx.execute(
                "INSERT INTO transfers (id, op, from_machine, to_machine, dest, name, count, state,
                                        wait, files, done_files, bytes, done_bytes, failed,
                                        no_trash, seq, at, ended)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'queued', NULL, ?8, 0, ?9, 0, 0, ?10, ?11,
                         ?12, NULL)",
                rusqlite::params![
                    t,
                    op,
                    from,
                    to,
                    dest,
                    name,
                    tops.len() as i64,
                    files as i64,
                    bytes as i64,
                    no_trash,
                    seq,
                    at
                ],
            )?;
            for (n, item) in items.iter().enumerate() {
                let top = &tops[item.top];
                let dest_rel = if item.rel.is_empty() {
                    top.name.clone()
                } else {
                    format!("{}/{}", top.name, item.rel)
                };
                let kind = item
                    .kind
                    .and_then(|k| serde_json::to_value(k).ok())
                    .and_then(|k| k.as_str().map(str::to_string));
                let (state, error) = match &item.error {
                    Some(e) => ("failed", Some(e.to_json().to_string())),
                    None => ("todo", None),
                };
                let trash = item
                    .rel
                    .is_empty()
                    .then_some(top.trash)
                    .flatten()
                    .map(i64::from);
                tx.execute(
                    "INSERT INTO transfer_items (transfer, seq, top, rel, kind, size, mtime, mode,
                                                 target, dest_rel, answer, state, error, trash)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'fail', ?11, ?12, ?13)",
                    rusqlite::params![
                        t,
                        n as i64,
                        top.path,
                        item.rel,
                        kind,
                        item.size.map(|s| s as i64),
                        item.mtime,
                        item.mode.flatten(),
                        item.target,
                        dest_rel,
                        state,
                        error,
                        trash
                    ],
                )?;
            }
            tx.commit()
        })
        .await;
    if let Err(e) = written {
        return e;
    }
    let mut notices = state.transfers.notices();
    state.transfers.enqueue(&id).await;
    let ended = async {
        loop {
            match notices.recv().await {
                Ok(TransferNotice::Ended { id: t, state, .. }) if t == id => {
                    return state.name().to_string();
                }
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return "the queue is gone".to_string(),
            }
        }
    };
    // An engine that stops without an end tells no one: this does not wait for it forever.
    tokio::time::timeout(Duration::from_secs(600), ended)
        .await
        .unwrap_or_else(|_| "the run ended without an end".to_string())
}

/// One write of a part (I5) on machine `m` through its side: `Ok(())` or the `SideError`, as
/// their `Debug` text.
pub async fn write(
    state: &TransfersInner,
    m: &str,
    id: &str,
    dest: &str,
    offset: u64,
    len: u64,
    body: Vec<u8>,
) -> String {
    let Some(id) = hub_files::transfer::target::FileId::parse(id) else {
        return "not a file id".to_string();
    };
    let side = match state.transfers.sides().side(&m.to_string()).await {
        Ok(side) => side,
        Err(e) => return format!("{:?}", Err::<(), _>(e)),
    };
    let body = Box::pin(futures_util::stream::iter([Ok::<_, std::io::Error>(
        axum::body::Bytes::from(body),
    )]));
    let written = side
        .write(&id, &PathBuf::from(dest), offset, len, body)
        .await;
    format!("{written:?}")
}
