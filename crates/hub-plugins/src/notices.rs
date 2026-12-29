//! What the user is to be told of the plugins that update themselves (PRD-67), worked out after every
//! batch ([`super::auto`]): at most one notice of what was updated, and one of what fails. The page
//! does not say what was updated anywhere else.
//!
//! As the Hub tries again every hour, a failure that can be over by itself is told once it has gone
//! on for a day, and any only once.
//!
//! That something was told is written down before it is sent (ADR-67-3): a core that stops in between
//! tells it once less, and never again after every start.

use std::path::Path;

use hub_agent_base::quota::MESSAGE_CHARS;
use hub_agent_base::registry::Record;
use hub_base::auth::sha256_hex;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::auto::{self, Found, Looked, NotChecked, Store};
use super::errors;
use super::folder::same_name;
use super::list::Install;
use super::package::Installed;
use super::pending::{self, Pending};
use super::removals;
use super::service::{AgentFailure, Failure, Inner};
use super::settings::{self, Setting};

/// Seconds something has to fail for before the user is told, when it may be over by itself.
const PATIENCE: i64 = 24 * 60 * 60;

/// How many characters of a reason that was cut are compared. Digits before the cut move it, and so
/// change what is left at the end.
const COMPARED: usize = 120;

/// The kind of a problem with an update; the other one is `check`.
const UPDATE: &str = "update";

/// An update of a plugin that the user was not told of yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Owed {
    /// The [`super::package::content_id`] of the new one. The store has another one when the core
    /// stopped before it was there.
    pub content: String,
    /// The ids of the agents where it turned the plugin off.
    pub off: Vec<String>,
}

/// One that makes no sense is as good as none.
pub(super) fn owed(c: &Connection, plugin: &str) -> rusqlite::Result<Option<Owed>> {
    let sql = "SELECT owed FROM plugin_auto WHERE plugin = ?1";
    let owed: Option<Option<String>> = c.query_row(sql, [plugin], |r| r.get(0)).optional()?;
    Ok(owed
        .flatten()
        .and_then(|owed| serde_json::from_str(&owed).ok()))
}

pub(super) fn owe(c: &Connection, plugin: &str, owed: Option<&Owed>) -> rusqlite::Result<()> {
    match owed {
        Some(owed) => c.execute(
            "INSERT INTO plugin_auto (plugin, owed) VALUES (?1, ?2)
             ON CONFLICT (plugin) DO UPDATE SET owed = excluded.owed",
            params![plugin, json!(owed).to_string()],
        )?,
        None => c.execute(
            "UPDATE plugin_auto SET owed = NULL WHERE plugin = ?1",
            [plugin],
        )?,
    };
    Ok(())
}

/// Nobody listens any more when the core stops.
pub(super) fn send(inner: &Inner, told: impl IntoIterator<Item = Option<Value>>) {
    for notice in told.into_iter().flatten() {
        let _ = inner.settings.notices.send(notice);
    }
}

fn notice(event: &str, of: &str, all: Vec<Value>) -> Option<Value> {
    let id = ulid::Ulid::new().to_string();
    (!all.is_empty()).then(|| json!({ "id": id, "event": event, of: all }))
}

/// The notice of every update that is owed and has reached an agent, which is not owed any more
/// then. Those that have not reached one wait. Not only of the plugins in the batch: a core can have
/// stopped before it told. `usable` are the ids of the agents that can be used now. Call it in a
/// transaction, with the shelf held.
pub(super) fn updated(
    c: &Connection,
    installed: &[Installed],
    records: &[Record],
    usable: &[String],
) -> rusqlite::Result<Option<Value>> {
    let (left, set, removals) = (pending::all(c)?, settings::all(c)?, removals::all(c)?);
    let mut updated = Vec::new();
    for own in installed {
        let name = &own.marker.plugin;
        if removals.iter().any(|r| same_name(&r.plugin, name)) {
            continue;
        }
        let Some(owed) = owed(c, name)? else {
            continue;
        };
        let is_there = own.marker.content.as_ref() == Some(&owed.content);
        if is_there && !has_reached_one(name, &left, &set, usable) {
            continue;
        }
        owe(c, name, None)?;
        if is_there {
            let names = records.iter().filter(|r| owed.off.contains(&r.id));
            let off: Vec<&str> = names.map(|r| r.name.as_str()).collect();
            updated.push(json!({ "name": name, "version": own.version, "off": off }));
        }
    }
    Ok(notice("updated", "plugins", updated))
}

/// Whether an agent uses what the store has of `plugin`, or none has to get it. One where it is off,
/// or that cannot be used, has no row either and need not have it.
fn has_reached_one(plugin: &str, left: &[Pending], set: &[Setting], usable: &[String]) -> bool {
    let left = left.iter().filter(|row| same_name(&row.plugin, plugin));
    let behind: Vec<&str> = left.map(|row| row.agent.as_str()).collect();
    let mut set = set.iter().filter(|set| same_name(&set.plugin, plugin));
    behind.is_empty()
        || set.any(|set| {
            set.is_on && usable.contains(&set.agent) && !behind.contains(&set.agent.as_str())
        })
}

/// A batch that is over.
pub(super) struct Over<'a> {
    /// Unix seconds.
    pub now: i64,
    /// [`Inner::work`].
    pub work: &'a Path,
    /// What the checks had found before it.
    pub found: &'a Found,
    /// What became of its plugins.
    pub looked: &'a [Looked],
}

impl Over<'_> {
    /// Whether the marketplace with the id `marketplace` was checked, however that ended.
    fn has_looked_at(&self, marketplace: &str) -> bool {
        let mut failed = self.found.failed.iter();
        self.found.succeeded.contains(marketplace)
            || failed.any(|failed| failed.marketplace == marketplace && failed.plugin.is_none())
    }
}

/// What is kept of the failures of a plugin or a marketplace.
#[derive(Debug, Clone, Default, PartialEq)]
struct Kept {
    /// Unix seconds of the first passing failure after the last time that it worked.
    failing_since: Option<i64>,
    /// The [`Problem::id`] of all that were told, not only of the last one: a reason that changes
    /// back and forth would be told every hour.
    told: Vec<String>,
}

/// An installed plugin that is not being removed.
struct Plugin {
    name: String,
    /// Its marketplace's id.
    marketplace: String,
    /// The id of the content the store has.
    content: Option<String>,
    is_on: bool,
    kept: Kept,
}

struct Marketplace {
    id: String,
    name: String,
    is_on: bool,
    kept: Kept,
}

/// Why something did not work.
struct Problem {
    kind: &'static str,
    /// The name of the plugin or the marketplace.
    name: String,
    why: Value,
    /// The same for the same problem.
    id: String,
    /// Whether it can be over by itself.
    is_passing: bool,
}

impl Kept {
    /// Goes on with the `problems` there are now, at least one; the first that is to be told, which
    /// counts as told then.
    fn go_on(&mut self, problems: Vec<Problem>, now: i64) -> Option<Problem> {
        self.failing_since = problems.iter().any(|problem| problem.is_passing).then(|| {
            // One in the future: the clock was changed.
            self.failing_since.map_or(now, |since| since.min(now))
        });
        let is_long = self
            .failing_since
            .is_some_and(|since| now - since >= PATIENCE);
        let mut problems = problems.into_iter();
        let next = problems
            .find(|problem| (is_long || !problem.is_passing) && !self.told.contains(&problem.id))?;
        self.told.push(next.id.clone());
        Some(next)
    }
}

/// The notice of what fails for a day, or cannot work, and was not told yet; what is told is written
/// down. Call it in a transaction, with the shelf held.
pub(super) fn failed(
    c: &Connection,
    installed: &[Installed],
    over: &Over,
) -> rusqlite::Result<Option<Value>> {
    let mut plugins = plugins(c, installed)?;
    let mut marketplaces = marketplaces(c)?;
    let of_plugins: Vec<Kept> = plugins.iter().map(|plugin| plugin.kept.clone()).collect();
    let of_marketplaces: Vec<Kept> = marketplaces.iter().map(|m| m.kept.clone()).collect();
    let problems = work_out(over, &mut plugins, &mut marketplaces);
    for (Plugin { name, kept, .. }, before) in plugins.iter().zip(of_plugins) {
        if *kept != before {
            c.execute(
                "INSERT INTO plugin_auto (plugin, failing_since, told) VALUES (?1, ?2, ?3)
                 ON CONFLICT (plugin) DO UPDATE
                 SET failing_since = excluded.failing_since, told = excluded.told",
                params![name, kept.failing_since, json!(kept.told).to_string()],
            )?;
        }
    }
    for (Marketplace { id, kept, .. }, before) in marketplaces.iter().zip(of_marketplaces) {
        if *kept != before {
            c.execute(
                "UPDATE plugin_marketplaces SET failing_since = ?2, told = ?3 WHERE id = ?1",
                params![id, kept.failing_since, json!(kept.told).to_string()],
            )?;
        }
    }
    let problem = |Problem {
                       kind, name, why, ..
                   }| json!({ "kind": kind, "name": name, "why": why });
    let problems = problems.into_iter().map(problem).collect();
    Ok(notice("failed", "problems", problems))
}

fn plugins(c: &Connection, installed: &[Installed]) -> rusqlite::Result<Vec<Plugin>> {
    let (off, removals) = (auto::all_off(c)?, removals::all(c)?);
    let mut plugins = Vec::new();
    for Installed { marker, .. } in installed {
        let name = &marker.plugin;
        if removals.iter().any(|r| same_name(&r.plugin, name)) {
            continue;
        }
        let sql = "SELECT failing_since, told FROM plugin_auto WHERE plugin = ?1";
        let kept = c.query_row(sql, [name], |r| kept(r.get(0)?, r.get(1)?));
        plugins.push(Plugin {
            is_on: auto::is_on(&off, name),
            kept: kept.optional()?.unwrap_or_default(),
            name: name.clone(),
            marketplace: marker.marketplace.clone(),
            content: marker.content.clone(),
        });
    }
    Ok(plugins)
}

fn marketplaces(c: &Connection) -> rusqlite::Result<Vec<Marketplace>> {
    let mut rows = c.prepare(
        "SELECT id, name, auto_update, failing_since, told FROM plugin_marketplaces
         ORDER BY added_at, rowid",
    )?;
    let read = |r: &rusqlite::Row| {
        Ok(Marketplace {
            id: r.get(0)?,
            name: r.get(1)?,
            is_on: r.get(2)?,
            kept: kept(r.get(3)?, r.get(4)?)?,
        })
    };
    rows.query_map([], read)?.collect()
}

fn kept(failing_since: Option<i64>, told: String) -> rusqlite::Result<Kept> {
    Ok(Kept {
        failing_since,
        told: serde_json::from_str(&told).unwrap_or_default(),
    })
}

/// What is to be told, the updates first; changes what is kept.
fn work_out(over: &Over, plugins: &mut [Plugin], marketplaces: &mut [Marketplace]) -> Vec<Problem> {
    let mut to_tell = Vec::new();
    for plugin in plugins {
        let mut of_it = marketplaces.iter();
        let is_checked = of_it.any(|m| m.id == plugin.marketplace && m.is_on);
        let looked = over.looked.iter();
        let looked = looked
            .filter(|_| plugin.is_on)
            .find(|looked| same_name(&looked.plugin, &plugin.name));
        if looked.is_some_and(|looked| matches!(looked.store, Store::Replaced)) {
            plugin.kept = Kept::default();
        }
        let mut problems = looked.map_or(Vec::new(), |looked| of_update(over, plugin, looked));
        problems.extend(of_check(over, plugin).filter(|_| is_checked));
        if !problems.is_empty() {
            to_tell.extend(plugin.kept.go_on(problems, over.now));
            continue;
        }
        // Without a problem it only works when somebody has looked: the first look after a start can
        // come before any check, and a plugin that is on is not in the batch when its user asked for
        // the same job.
        let is_known = match looked {
            Some(looked) => !matches!(looked.store, Store::Unknown),
            None => !plugin.is_on,
        };
        if is_known && (!is_checked || over.has_looked_at(&plugin.marketplace)) {
            plugin.kept = Kept::default();
        }
    }
    // Of one plugin only one is told, which can be of its check.
    to_tell.sort_by_key(|problem| problem.kind != UPDATE);
    for marketplace in marketplaces {
        if over.found.succeeded.contains(&marketplace.id) {
            marketplace.kept = Kept::default();
        }
        let mut failed = over.found.failed.iter();
        let failed = failed.find(|failed| {
            marketplace.is_on && failed.marketplace == marketplace.id && failed.plugin.is_none()
        });
        if let Some(NotChecked { why, .. }) = failed {
            let problem = not_checked(over, &marketplace.name, why);
            to_tell.extend(marketplace.kept.go_on(vec![problem], over.now));
        }
    }
    to_tell
}

/// Why the plugin could not be updated, in the order it is told.
fn of_update(over: &Over, plugin: &Plugin, looked: &Looked) -> Vec<Problem> {
    let problem = |why: Value, id, is_passing| Problem {
        kind: UPDATE,
        name: plugin.name.clone(),
        why,
        id,
        is_passing,
    };
    let mut problems = Vec::new();
    match &looked.store {
        Store::NotReplaced { why, content } => {
            let text = without_what_changes(&why.message, over.work);
            let id = id_of(why.code, &json!(text), content.as_deref());
            problems.push(problem(json!(why), id, true));
        }
        Store::CantInstall {
            blocked,
            extras,
            id,
        } => {
            let failure = Failure::from(errors::cant_install_plugin());
            let id = id_of(failure.code, &json!(blocked), Some(id));
            let mut why = json!(failure);
            (why["blocked"], why["extras"]) = (json!(blocked), json!(extras));
            // Its files may only not be readable just now.
            problems.push(problem(why, id, *blocked == Install::Unreadable));
        }
        Store::Same | Store::Replaced | Store::Unknown => {}
    }
    let behind = looked.behind.iter().map(|behind| AgentFailure {
        agent: behind.agent.clone(),
        name: behind.name.clone(),
        message: behind.why.clone(),
    });
    if let Err(failure) = Failure::in_agents(behind.collect()) {
        let failures = failure.failures.iter();
        let mut texts: Vec<_> = failures
            .map(|f| (&f.agent, without_what_changes(&f.message, over.work)))
            .collect();
        texts.sort();
        let id = id_of(failure.code, &json!(texts), plugin.content.as_deref());
        let failures = failure.failures.iter();
        let failures = failures.map(|f| json!({ "agent": f.name, "message": f.message }));
        let mut why = json!(failure);
        why["failures"] = failures.collect();
        problems.push(problem(why, id, true));
    }
    problems
}

/// Why the plugin, which is kept elsewhere, could not be checked.
fn of_check(over: &Over, plugin: &Plugin) -> Option<Problem> {
    let mut failed = over.found.failed.iter();
    let failed = failed.find(|failed| {
        let name = failed.plugin.as_ref();
        failed.marketplace == plugin.marketplace
            && name.is_some_and(|name| same_name(name, &plugin.name))
    })?;
    Some(not_checked(over, &plugin.name, &failed.why))
}

fn not_checked(over: &Over, name: &str, why: &Failure) -> Problem {
    let text = without_what_changes(&why.message, over.work);
    Problem {
        kind: "check",
        name: name.to_string(),
        why: json!(why),
        id: id_of(why.code, &json!(text), None),
        is_passing: true,
    }
}

/// `content` is the id of what could not be installed.
fn id_of(code: &str, text: &Value, content: Option<&str>) -> String {
    sha256_hex(&json!([code, text, content]).to_string())
}

/// `text` without what is another one every time: the paths in the folder `work`, each up to the next
/// space or quote, and digits, as in how long git waited. `text` is masked: of one that was cut then,
/// only the first [`COMPARED`] characters are left.
fn without_what_changes(text: &str, work: &Path) -> String {
    // Git writes them with slashes on Windows too. The length stays the same.
    let slashed = |text: &str| text.replace('\\', "/");
    let start = format!("{}/", slashed(&work.to_string_lossy()));
    let mut rest = text;
    let mut kept = String::new();
    while let Some(at) = slashed(rest).find(&start) {
        kept.push_str(&rest[..at]);
        let path = &rest[at + start.len()..];
        let is_end = |c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '`');
        rest = &path[path.find(is_end).unwrap_or(path.len())..];
    }
    kept.push_str(rest);
    kept.retain(|c| !c.is_ascii_digit());
    // One cut at a space is a character shorter.
    let is_cut = text.ends_with('…') || text.chars().count() >= MESSAGE_CHARS;
    match is_cut {
        true => kept.chars().take(COMPARED).collect(),
        false => kept,
    }
}

#[cfg(test)]
mod tests;
