use std::collections::{BTreeMap, BTreeSet, HashMap};

use hub_agent_base::session::Variables;
use rusqlite::{Connection, OptionalExtension};

/// Every value there is.
#[derive(Default)]
pub(crate) struct Values {
    shared: BTreeMap<String, String>,
    /// By the agent's id.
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

    /// The name of every variable, in order.
    pub(crate) fn names(&self) -> BTreeSet<&str> {
        let own = self.own.values().flat_map(BTreeMap::keys);
        self.shared.keys().chain(own).map(String::as_str).collect()
    }

    /// Whether there is a shared value (`None`) or one of the agent's own.
    pub(crate) fn has(&self, name: &str, agent_id: Option<&str>) -> bool {
        match agent_id {
            None => self.shared.contains_key(name),
            Some(id) => self.own.get(id).is_some_and(|own| own.contains_key(name)),
        }
    }

    /// What the agent is to have: its own value of a name, else the shared one. The only place that
    /// says so.
    pub(crate) fn of(&self, agent_id: &str) -> Variables {
        let mut all = self.shared.clone();
        if let Some(own) = self.own.get(agent_id) {
            all.extend(own.clone());
        }
        Variables(all)
    }
}

/// The shared value (`None`) or the agent's own.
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
