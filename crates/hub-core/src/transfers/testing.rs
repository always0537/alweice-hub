//! A transfer planned, written and run the way PRD39-S4b's queue will, for the tests that run
//! two real cores before that queue exists (`test-hooks` only).

use std::path::PathBuf;

use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;

use super::run::RunEvent;
use super::run::side::Sides;
use crate::files::transfer::source::PlanLine;
use crate::server::AppState;

/// Plans `paths` on `from` (one batch), writes the transfer to `dest` on `to` with every item
/// under its own name and the answer `fail`, and runs it: how it ended, or why it did not run.
pub(crate) async fn run(
    state: &AppState,
    op: &str,
    from: &str,
    paths: Vec<String>,
    to: &str,
    dest: &str,
    no_trash: Option<&str>,
) -> String {
    let x = match state.transfer_sides.side(&from.to_string()).await {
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
    let at = state.config.clock.now().saturating_mul(1000);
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
            let tx = c.transaction()?;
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
    let mut run = state.transfer_runner.start(id, CancellationToken::new());
    while let Some(event) = run.events.recv().await {
        match event {
            RunEvent::Resumed => run.resume(),
            RunEvent::Ended(end) => return end.name().to_string(),
            _ => {}
        }
    }
    "the run ended without an end".to_string()
}

/// One write of a part (I5) on machine `m` through its side: `Ok(())` or the `SideError`, as
/// their `Debug` text.
pub(crate) async fn write(
    state: &AppState,
    m: &str,
    id: &str,
    dest: &str,
    offset: u64,
    len: u64,
    body: Vec<u8>,
) -> String {
    let Some(id) = crate::files::transfer::target::FileId::parse(id) else {
        return "not a file id".to_string();
    };
    let side = match state.transfer_sides.side(&m.to_string()).await {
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
