use std::collections::{BTreeMap, HashMap};
use std::ffi::{OsStr, OsString};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use hub_base::{CoreConfig, Db};
use hub_platform::script::{Leftovers, NotStarted, Script, find_program, run_script};
use rusqlite::params;
use serde::Serialize;
use serde_json::json;

use super::{Entry, Inner, MachineId, Machines};

#[cfg(test)]
mod tests;

const MAX_CHARS: usize = 4096;

const LIMIT: Duration = Duration::from_secs(2 * 60);

pub(super) const NOT_CLOSED: &str = "A quotation mark is not closed.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptState {
    Set,
    Running,
    Failed,
}

#[async_trait]
pub trait ScriptVariables: Send + Sync {
    async fn of_the_default_agent(&self) -> Result<BTreeMap<String, String>, String>;
}

#[async_trait]
pub(crate) trait ScriptRunner: Send + Sync {
    async fn run(&self, script: &str) -> Result<(), String>;
}

#[derive(Default)]
pub(crate) struct RunsHere {
    pub search_path: Option<OsString>,
    pub variables: Arc<OnceLock<Arc<dyn ScriptVariables>>>,
}

#[async_trait]
impl ScriptRunner for RunsHere {
    async fn run(&self, script: &str) -> Result<(), String> {
        let command = command_of(script)?;
        let variables = match self.variables.get() {
            Some(variables) => variables.of_the_default_agent().await?,
            None => BTreeMap::new(),
        };
        let home = hub_platform::native().home_dir();
        let script = Script {
            command: &command,
            cwd: &home.map_err(|e| e.to_string())?,
            limit: LIMIT,
            leftovers: Leftovers::Keep,
        };
        let ended = run_script(script, self.search_path.as_deref(), |cmd| {
            cmd.envs(variables);
        });
        let ended = ended.await.map_err(reason)?;
        ended.failure(LIMIT).map_or(Ok(()), Err)
    }
}

fn reason(not_started: NotStarted) -> String {
    match not_started {
        NotStarted::NoFolder(why) | NotStarted::NoProgram(why) | NotStarted::Other(why) => why,
    }
}

pub(crate) fn search_path(config: &CoreConfig) -> Option<OsString> {
    let given = config.search_path.clone();
    given.or_else(|| std::env::var_os("PATH"))
}

pub(super) fn checked(raw: &str, search_path: Option<&OsStr>) -> Result<Option<String>, String> {
    let script = raw.trim();
    if script.chars().count() > MAX_CHARS {
        return Err(format!(
            "A connection script is at most {MAX_CHARS} characters."
        ));
    }
    if script.contains(char::is_control) {
        return Err("A connection script is one line, without control characters.".to_string());
    }
    let command = command_of(script)?;
    let Some(program) = command.first() else {
        return Ok(None);
    };
    find_program(program, search_path).map_err(reason)?;
    Ok(Some(script.to_string()))
}

pub(super) fn command_of(script: &str) -> Result<Vec<String>, String> {
    let (mut words, mut word) = (Vec::new(), None::<String>);
    let mut is_quoted = false;
    for c in script.chars() {
        match c {
            '"' => {
                is_quoted = !is_quoted;
                word.get_or_insert_default();
            }
            c if c.is_whitespace() && !is_quoted => words.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    if is_quoted {
        return Err(NOT_CLOSED.to_string());
    }
    words.extend(word);
    Ok(words)
}

pub(crate) async fn load_scripts(db: &Db) -> Result<HashMap<MachineId, String>, String> {
    db.call(|conn| {
        let mut stmt = conn
            .prepare("SELECT id, connect_script FROM machines WHERE connect_script IS NOT NULL")?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    })
    .await
}

pub(super) async fn store_script(
    db: &Db,
    id: &MachineId,
    script: Option<String>,
) -> Result<usize, String> {
    let id = id.clone();
    db.call(move |conn| {
        conn.execute(
            "UPDATE machines SET connect_script = ?1 WHERE id = ?2",
            params![script, id],
        )
    })
    .await
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub(super) struct ConnectScript {
    pub script: Option<String>,
    pub error: Option<String>,
}

impl Entry {
    pub(super) fn script_state(&self) -> Option<ScriptState> {
        if self.attempt.as_ref().is_some_and(|a| a.runs_script) {
            return Some(ScriptState::Running);
        }
        if self.script_error.is_some() {
            return Some(ScriptState::Failed);
        }
        self.script.as_ref().map(|_| ScriptState::Set)
    }

    pub(super) fn forget_script_failure(&mut self) {
        self.script_error = None;
        self.script_failed_at = None;
    }
}

impl Inner {
    pub(super) fn tell_script(&self, entry: &mut Entry) {
        let script = entry.script_state();
        if entry.told_script != script {
            entry.told_script = script;
            let data = json!({ "id": entry.row.id, "script": script });
            (self.publish)("machine.script", data);
        }
    }
}

impl Machines {
    pub(super) fn connect_script(&self, id: &MachineId) -> Option<ConnectScript> {
        let table = self.inner.table();
        let entry = table.entries.get(id)?;
        Some(ConnectScript {
            script: entry.script.clone(),
            error: entry.script_error.clone(),
        })
    }

    pub fn set_connect_script(&self, id: &MachineId, script: Option<String>) {
        let mut table = self.inner.table();
        if let Some(entry) = table.entries.get_mut(id) {
            entry.script = script;
            entry.script_edits += 1;
            entry.forget_script_failure();
            self.inner.tell_script(entry);
        }
    }
}
