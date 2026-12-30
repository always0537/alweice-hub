use std::collections::{BTreeMap, BTreeSet, HashMap};

use hub_agent_base::registry;
use hub_agent_base::session::Variables;
use hub_agent_base::{AgentError, Kinds};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

#[derive(Default)]
pub(crate) struct Values {
    shared: BTreeMap<String, String>,
    own: HashMap<String, BTreeMap<String, String>>,
}

impl Values {
    pub(crate) fn read(conn: &Connection) -> rusqlite::Result<Values> {
        let mut stmt = conn.prepare("SELECT name, agent_id, value FROM agent_variables")?;
        let mut rows = stmt.query([])?;
        let mut values = Values::default();
        while let Some(row) = rows.next()? {
            let of = match row.get(1)? {
                Some(agent) => values.own.entry(agent).or_default(),
                None => &mut values.shared,
            };
            of.insert(row.get(0)?, row.get(2)?);
        }
        Ok(values)
    }

    pub(crate) fn names(&self) -> BTreeSet<&str> {
        let own = self.own.values().flat_map(BTreeMap::keys);
        self.shared.keys().chain(own).map(String::as_str).collect()
    }

    pub(crate) fn has(&self, name: &str, agent_id: Option<&str>) -> bool {
        match agent_id {
            None => self.shared.contains_key(name),
            Some(id) => self.own.get(id).is_some_and(|own| own.contains_key(name)),
        }
    }

    pub(crate) fn of(&self, agent_id: &str) -> Variables {
        let mut all = self.shared.clone();
        if let Some(own) = self.own.get(agent_id) {
            all.extend(own.clone());
        }
        Variables(all)
    }
}

pub(super) fn value(
    conn: &Connection,
    name: &str,
    agent_id: Option<&str>,
) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT value FROM agent_variables WHERE name = ?1 AND agent_id IS ?2",
        (name, agent_id),
        |row| row.get(0),
    )
    .optional()
}

pub(super) struct NewValue {
    pub name: String,
    pub agent: Option<String>,
    pub value: String,
}

pub(super) fn set(
    conn: &mut Connection,
    kinds: &Kinds,
    new: &[NewValue],
) -> Result<(), AgentError> {
    let failed = |e: rusqlite::Error| AgentError::Db(e.to_string());
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(failed)?;
    for NewValue { name, agent, value } in new {
        if let Some(id) = agent {
            let record = registry::record(&tx, id)?;
            kinds.find(&record.kind).ok_or(AgentError::NotFound)?;
        }
        tx.execute(
            "INSERT INTO agent_variables (name, agent_id, value) VALUES (?1, ?2, ?3)
             ON CONFLICT (name, ifnull(agent_id, '')) DO UPDATE SET value = excluded.value",
            (name, agent, value),
        )
        .map_err(failed)?;
    }
    tx.commit().map_err(failed)
}

pub(super) fn delete(
    conn: &Connection,
    name: &str,
    agent_id: Option<&str>,
) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM agent_variables WHERE name = ?1 AND (?2 IS NULL OR agent_id = ?2)",
        (name, agent_id),
    )
}
