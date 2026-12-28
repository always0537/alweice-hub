//! The SQL of the `folders` table: the last known kind and branch of each working folder.
//! Synchronous; run through `Db::call`.

use rusqlite::{Connection, params};

use super::{FolderKind, Known, RepoView};

/// Writes what is known of the folder `cwd_key`, replacing what was there.
pub(crate) fn save(conn: &Connection, cwd_key: &str, known: &Known) -> rusqlite::Result<()> {
    let repo = known.repo.as_ref();
    conn.execute(
        "INSERT INTO folders (cwd_key, kind, repo_key, repo_name, repo_root, subpath, branch, head)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(cwd_key) DO UPDATE SET kind = excluded.kind, repo_key = excluded.repo_key,
             repo_name = excluded.repo_name, repo_root = excluded.repo_root,
             subpath = excluded.subpath, branch = excluded.branch, head = excluded.head",
        params![
            cwd_key,
            kind_text(known.kind),
            repo.map(|r| &r.key),
            repo.map(|r| &r.name),
            repo.map(|r| &r.root),
            known.subpath,
            known.branch,
            known.head,
        ],
    )?;
    Ok(())
}

/// Forgets the folder `cwd_key`.
pub(crate) fn delete(conn: &Connection, cwd_key: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM folders WHERE cwd_key = ?1", [cwd_key])?;
    Ok(())
}

/// Every folder known, by key.
pub(crate) fn load_all(conn: &Connection) -> rusqlite::Result<Vec<(String, Known)>> {
    let mut stmt = conn.prepare(
        "SELECT cwd_key, kind, repo_key, repo_name, repo_root, subpath, branch, head
         FROM folders ORDER BY cwd_key",
    )?;
    stmt.query_map([], |r| {
        let kind: Option<String> = r.get(1)?;
        let (key, name, root): (Option<String>, Option<String>, Option<String>) =
            (r.get(2)?, r.get(3)?, r.get(4)?);
        let repo = match (key, name, root) {
            (Some(key), Some(name), Some(root)) => Some(RepoView { key, name, root }),
            _ => None,
        };
        Ok((
            r.get(0)?,
            Known {
                kind: kind.as_deref().map_or(FolderKind::Unknown, kind_of),
                repo,
                subpath: r.get(5)?,
                branch: r.get(6)?,
                head: r.get(7)?,
            },
        ))
    })?
    .collect()
}

fn kind_text(kind: FolderKind) -> &'static str {
    match kind {
        FolderKind::Main => "main",
        FolderKind::Worktree => "worktree",
        FolderKind::Plain => "plain",
        FolderKind::Unknown => "unknown",
    }
}

/// A stored kind; anything else is `Unknown`.
fn kind_of(text: &str) -> FolderKind {
    match text {
        "main" => FolderKind::Main,
        "worktree" => FolderKind::Worktree,
        "plain" => FolderKind::Plain,
        _ => FolderKind::Unknown,
    }
}
