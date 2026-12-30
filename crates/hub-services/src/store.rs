//! The tables of the services.

use std::collections::BTreeMap;
use std::sync::Arc;

use hub_base::tool::ServiceSwitches;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::Value;

use crate::secret::Secret;
use crate::settings::{Allowed, Known, Setting, Switch};

/// The sign-in to one service, and what was read with it; the columns say what each is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SignIn {
    /// Which one this is in this run of the Hub: another after each time the user signs in.
    pub(crate) number: u64,
    pub(crate) client_id: String,
    pub(crate) access_token: Option<Secret>,
    pub(crate) expires_at: Option<i64>,
    pub(crate) refresh_token: Option<Secret>,
    pub(crate) renewed_at: Option<i64>,
    pub(crate) problem: Option<String>,
    pub(crate) account: Option<String>,
    pub(crate) sites: Option<Vec<String>>,
    pub(crate) tools: Option<Arc<Vec<Value>>>,
    pub(crate) listed_at: Option<i64>,
    pub(crate) list_problem: Option<String>,
}

/// What the Hub is called at `service` when the browser comes back to `redirect_uri`.
pub(crate) fn client(
    c: &Connection,
    service: &str,
    redirect_uri: &str,
) -> rusqlite::Result<Option<String>> {
    c.query_row(
        "SELECT client_id FROM service_clients WHERE service = ?1 AND redirect_uri = ?2",
        [service, redirect_uri],
        |r| r.get(0),
    )
    .optional()
}

pub(crate) fn save_client(
    c: &Connection,
    service: &str,
    redirect_uri: &str,
    client_id: &str,
) -> rusqlite::Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO service_clients (service, redirect_uri, client_id)
         VALUES (?1, ?2, ?3)",
        params![service, redirect_uri, client_id],
    )?;
    Ok(())
}

/// The service no longer knows the Hub by this name.
pub(crate) fn forget_client(
    c: &Connection,
    service: &str,
    client_id: &str,
) -> rusqlite::Result<()> {
    c.execute(
        "DELETE FROM service_clients WHERE service = ?1 AND client_id = ?2",
        [service, client_id],
    )?;
    Ok(())
}

fn app(c: &Connection, service: &str) -> rusqlite::Result<Option<String>> {
    c.query_row(
        "SELECT client_id FROM service_apps WHERE service = ?1",
        [service],
        |r| r.get(0),
    )
    .optional()
}

pub(crate) fn save_app(c: &Connection, service: &str, client_id: &str) -> rusqlite::Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO service_apps (service, client_id) VALUES (?1, ?2)",
        [service, client_id],
    )?;
    Ok(())
}

pub(crate) fn known(c: &Connection, service: &str) -> rusqlite::Result<Known> {
    let mut settings = c.prepare("SELECT tool, setting FROM service_tools WHERE service = ?1")?;
    let settings = settings.query_map([service], |r| {
        let setting = match r.get::<_, String>(1)?.as_str() {
            "ask" => Setting::Ask,
            // The strictest for one only a newer Hub knows.
            _ => Setting::Off,
        };
        Ok((r.get(0)?, setting))
    })?;
    let mut allowed =
        c.prepare("SELECT machine, session, tool FROM service_allowed WHERE service = ?1")?;
    let allowed = allowed.query_map([service], |r| {
        Ok(Allowed {
            machine: r.get(0)?,
            session: r.get(1)?,
            tool: r.get(2)?,
        })
    })?;
    Ok(Known {
        sign_in: sign_in(c, service)?,
        app_client_id: app(c, service)?,
        settings: settings.collect::<rusqlite::Result<_>>()?,
        allowed: allowed.collect::<rusqlite::Result<_>>()?,
        switches: switches(c, service)?,
    })
}

fn switches(c: &Connection, service: &str) -> rusqlite::Result<BTreeMap<String, ServiceSwitches>> {
    let mut switches = BTreeMap::<String, ServiceSwitches>::new();
    let mut agents = c.prepare("SELECT machine, agent FROM service_agents WHERE service = ?1")?;
    let mut rows = agents.query([service])?;
    while let Some(r) = rows.next()? {
        let on_machine = switches.entry(r.get(0)?).or_default();
        on_machine.off.insert(r.get(1)?);
    }
    let mut projects =
        c.prepare("SELECT machine, project, kind, is_on FROM service_projects WHERE service = ?1")?;
    let mut rows = projects.query([service])?;
    while let Some(r) = rows.next()? {
        let on_machine = switches.entry(r.get(0)?).or_default();
        let kinds = on_machine.projects.entry(r.get(1)?).or_default();
        kinds.insert(r.get(2)?, r.get(3)?);
    }
    Ok(switches)
}

fn sign_in(c: &Connection, service: &str) -> rusqlite::Result<Option<SignIn>> {
    c.query_row(
        "SELECT client_id, access_token, expires_at, refresh_token, renewed_at, problem, account,
                sites, tools, listed_at, list_problem
         FROM service_sign_ins WHERE service = ?1",
        [service],
        |r| {
            let secret = |at| r.get::<_, Option<String>>(at).map(|text| text.map(Secret));
            Ok(SignIn {
                number: 0,
                client_id: r.get(0)?,
                access_token: secret(1)?,
                expires_at: r.get(2)?,
                refresh_token: secret(3)?,
                renewed_at: r.get(4)?,
                problem: r.get(5)?,
                account: r.get(6)?,
                sites: json(r, 7)?,
                tools: json(r, 8)?.map(Arc::new),
                listed_at: r.get(9)?,
                list_problem: r.get(10)?,
            })
        },
    )
    .optional()
}

/// What makes no sense is as if it were not there: it is read from the service again.
fn json<T: serde::de::DeserializeOwned>(r: &Row, at: usize) -> rusqlite::Result<Option<T>> {
    let text: Option<String> = r.get(at)?;
    Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
}

pub(crate) fn save_sign_in(c: &Connection, service: &str, s: &SignIn) -> rusqlite::Result<()> {
    let secret = |secret: &Option<Secret>| secret.as_ref().map(|secret| secret.0.clone());
    let sites = s.sites.as_ref().map(|sites| Value::from(sites.clone()));
    let tools = s.tools.as_ref().map(|tools| Value::from(tools.to_vec()));
    c.execute(
        "INSERT OR REPLACE INTO service_sign_ins
             (service, client_id, access_token, expires_at, refresh_token, renewed_at, problem,
              account, sites, tools, listed_at, list_problem)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            service,
            s.client_id,
            secret(&s.access_token),
            s.expires_at,
            secret(&s.refresh_token),
            s.renewed_at,
            s.problem,
            s.account,
            sites.map(|sites| sites.to_string()),
            tools.map(|tools| tools.to_string()),
            s.listed_at,
            s.list_problem,
        ],
    )?;
    Ok(())
}

pub(crate) fn remove_sign_in(c: &Connection, service: &str) -> rusqlite::Result<()> {
    c.execute("DELETE FROM service_sign_ins WHERE service = ?1", [service])?;
    c.execute("DELETE FROM service_clients WHERE service = ?1", [service])?;
    Ok(())
}

/// `tool` is its name at the service.
pub(crate) fn save_setting(
    c: &Connection,
    service: &str,
    tool: &str,
    setting: Setting,
) -> rusqlite::Result<()> {
    let setting = match setting {
        Setting::Off => "off",
        Setting::Ask => "ask",
        Setting::Allow => {
            c.execute(
                "DELETE FROM service_tools WHERE service = ?1 AND tool = ?2",
                [service, tool],
            )?;
            return Ok(());
        }
    };
    c.execute(
        "INSERT OR REPLACE INTO service_tools (service, tool, setting) VALUES (?1, ?2, ?3)",
        [service, tool, setting],
    )?;
    Ok(())
}

pub(crate) fn save_switch(
    c: &Connection,
    service: &str,
    machine: &str,
    switch: &Switch,
) -> rusqlite::Result<()> {
    match switch {
        Switch::Agent { agent, on: true } => c.execute(
            "DELETE FROM service_agents WHERE service = ?1 AND machine = ?2 AND agent = ?3",
            [service, machine, agent],
        )?,
        Switch::Agent { agent, on: false } => c.execute(
            "INSERT OR IGNORE INTO service_agents (service, machine, agent) VALUES (?1, ?2, ?3)",
            [service, machine, agent],
        )?,
        Switch::Project {
            project,
            kind,
            on: None,
        } => c.execute(
            "DELETE FROM service_projects
             WHERE service = ?1 AND machine = ?2 AND project = ?3 AND kind = ?4",
            [service, machine, project, kind],
        )?,
        Switch::Project {
            project,
            kind,
            on: Some(on),
        } => c.execute(
            "INSERT OR REPLACE INTO service_projects (service, machine, project, kind, is_on)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![service, machine, project, kind, on],
        )?,
    };
    Ok(())
}

pub(crate) fn allow(c: &Connection, service: &str, allowed: &Allowed) -> rusqlite::Result<()> {
    c.execute(
        "INSERT OR IGNORE INTO service_allowed (machine, session, service, tool)
         VALUES (?1, ?2, ?3, ?4)",
        [&allowed.machine, &allowed.session, service, &allowed.tool],
    )?;
    Ok(())
}

pub(crate) fn clear_allowed_tool(
    c: &Connection,
    service: &str,
    tool: &str,
) -> rusqlite::Result<()> {
    c.execute(
        "DELETE FROM service_allowed WHERE service = ?1 AND tool = ?2",
        [service, tool],
    )?;
    Ok(())
}

pub(crate) fn clear_allowed(c: &Connection, service: &str) -> rusqlite::Result<()> {
    c.execute("DELETE FROM service_allowed WHERE service = ?1", [service])?;
    Ok(())
}

#[cfg(test)]
mod tests;
