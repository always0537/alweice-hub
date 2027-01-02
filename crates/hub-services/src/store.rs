use std::collections::BTreeMap;
use std::sync::Arc;

use hub_live::tool::ServiceSwitches;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::Value;

use crate::accounts::Account;
use crate::app::OwnApp;
use crate::secret::Secret;
use crate::settings::{Allowed, Known, Setting, Switch};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SignIn {
    pub(crate) number: u64,
    pub(crate) client_id: String,
    pub(crate) access_token: Option<Secret>,
    pub(crate) expires_at: Option<i64>,
    pub(crate) refresh_token: Option<Secret>,
    pub(crate) renewed_at: Option<i64>,
    pub(crate) problem: Option<String>,
    pub(crate) signed_in_as: Option<String>,
    pub(crate) identity: Option<String>,
    pub(crate) sites: Option<Vec<String>>,
    pub(crate) tools: Option<Arc<Vec<Value>>>,
    pub(crate) listed_at: Option<i64>,
    pub(crate) list_problem: Option<String>,
}

pub(crate) fn accounts(c: &Connection, service: &str) -> rusqlite::Result<Vec<Account>> {
    let mut accounts = c.prepare(
        "SELECT id, name, about, starts_on, signed_in_once FROM service_accounts
         WHERE service = ?1 ORDER BY place",
    )?;
    let accounts = accounts.query_map([service], |r| {
        Ok(Account {
            id: r.get(0)?,
            name: r.get(1)?,
            about: r.get(2)?,
            starts_on: r.get(3)?,
            signed_in_once: r.get(4)?,
        })
    })?;
    accounts.collect()
}

pub(crate) fn add_account(
    c: &Connection,
    service: &str,
    name: &str,
    about: &str,
    starts_on: bool,
) -> rusqlite::Result<Account> {
    let id = c.query_row(
        "INSERT INTO service_accounts (id, service, name, about, starts_on, signed_in_once, place)
         VALUES (lower(hex(randomblob(16))), ?1, ?2, ?3, ?4, 0,
                 (SELECT COALESCE(MAX(place), 0) + 1 FROM service_accounts WHERE service = ?1))
         RETURNING id",
        params![service, name, about, starts_on],
        |r| r.get(0),
    )?;
    Ok(Account {
        id,
        name: name.to_string(),
        about: about.to_string(),
        starts_on,
        signed_in_once: false,
    })
}

pub(crate) fn copy_settings(c: &Connection, from: &str, to: &str) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO service_tools (account_id, tool, setting)
         SELECT ?2, tool, setting FROM service_tools WHERE account_id = ?1",
        [from, to],
    )?;
    c.execute(
        "INSERT INTO service_apps (account_id, client_id, client_secret)
         SELECT ?2, client_id, client_secret FROM service_apps WHERE account_id = ?1",
        [from, to],
    )?;
    Ok(())
}

pub(crate) fn describe_account(
    c: &Connection,
    account: &str,
    name: &str,
    about: &str,
) -> rusqlite::Result<()> {
    c.execute(
        "UPDATE service_accounts SET name = ?2, about = ?3 WHERE id = ?1",
        [account, name, about],
    )?;
    Ok(())
}

pub(crate) fn remove_account(c: &Connection, account: &str) -> rusqlite::Result<()> {
    for table in [
        "service_sign_ins",
        "service_clients",
        "service_tools",
        "service_allowed",
        "service_agents",
        "service_projects",
        "service_apps",
    ] {
        let sql = format!("DELETE FROM {table} WHERE account_id = ?1");
        c.execute(&sql, [account])?;
    }
    c.execute("DELETE FROM service_accounts WHERE id = ?1", [account])?;
    Ok(())
}

pub(crate) fn note_signed_in_once(c: &Connection, account: &str) -> rusqlite::Result<()> {
    let note = "UPDATE service_accounts SET signed_in_once = 1 WHERE id = ?1";
    c.execute(note, [account])?;
    Ok(())
}

pub(crate) fn client(
    c: &Connection,
    account: &str,
    redirect_uri: &str,
) -> rusqlite::Result<Option<String>> {
    c.query_row(
        "SELECT client_id FROM service_clients WHERE account_id = ?1 AND redirect_uri = ?2",
        [account, redirect_uri],
        |r| r.get(0),
    )
    .optional()
}

pub(crate) fn save_client(
    c: &Connection,
    account: &str,
    redirect_uri: &str,
    client_id: &str,
) -> rusqlite::Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO service_clients (account_id, redirect_uri, client_id)
         VALUES (?1, ?2, ?3)",
        params![account, redirect_uri, client_id],
    )?;
    Ok(())
}

pub(crate) fn forget_client(
    c: &Connection,
    account: &str,
    client_id: &str,
) -> rusqlite::Result<()> {
    c.execute(
        "DELETE FROM service_clients WHERE account_id = ?1 AND client_id = ?2",
        [account, client_id],
    )?;
    Ok(())
}

fn app(c: &Connection, account: &str) -> rusqlite::Result<Option<OwnApp>> {
    c.query_row(
        "SELECT client_id, client_secret FROM service_apps WHERE account_id = ?1",
        [account],
        |r| {
            Ok(OwnApp {
                client_id: r.get(0)?,
                client_secret: r.get::<_, Option<String>>(1)?.map(Secret),
            })
        },
    )
    .optional()
}

pub(crate) fn save_app(c: &Connection, account: &str, app: &OwnApp) -> rusqlite::Result<()> {
    let client_secret = app.client_secret.as_ref().map(|secret| &secret.0);
    c.execute(
        "INSERT OR REPLACE INTO service_apps (account_id, client_id, client_secret)
         VALUES (?1, ?2, ?3)",
        params![account, app.client_id, client_secret],
    )?;
    Ok(())
}

pub(crate) fn known(c: &Connection, account: Account) -> rusqlite::Result<Known> {
    let id = &account.id;
    let mut settings =
        c.prepare("SELECT tool, setting FROM service_tools WHERE account_id = ?1")?;
    let settings = settings.query_map([id], |r| {
        let setting = match r.get::<_, String>(1)?.as_str() {
            "ask" => Setting::Ask,
            // A newer Hub may have saved a setting this one does not know.
            _ => Setting::Off,
        };
        Ok((r.get(0)?, setting))
    })?;
    let mut allowed =
        c.prepare("SELECT machine, session, tool FROM service_allowed WHERE account_id = ?1")?;
    let allowed = allowed.query_map([id], |r| {
        Ok(Allowed {
            machine: r.get(0)?,
            session: r.get(1)?,
            tool: r.get(2)?,
        })
    })?;
    Ok(Known {
        sign_in: sign_in(c, id)?,
        app: app(c, id)?,
        settings: settings.collect::<rusqlite::Result<_>>()?,
        allowed: allowed.collect::<rusqlite::Result<_>>()?,
        switches: switches(c, &account)?,
        account,
    })
}

fn switches(
    c: &Connection,
    account: &Account,
) -> rusqlite::Result<BTreeMap<String, ServiceSwitches>> {
    let none = || ServiceSwitches::starting(account.starts_on);
    let mut switches = BTreeMap::<String, ServiceSwitches>::new();
    let mut agents =
        c.prepare("SELECT machine, agent, is_on FROM service_agents WHERE account_id = ?1")?;
    let mut rows = agents.query([&account.id])?;
    while let Some(r) = rows.next()? {
        let on_machine = switches.entry(r.get(0)?).or_insert_with(none);
        on_machine.agents.insert(r.get(1)?, r.get(2)?);
    }
    let mut projects = c.prepare(
        "SELECT machine, project, kind, is_on FROM service_projects WHERE account_id = ?1",
    )?;
    let mut rows = projects.query([&account.id])?;
    while let Some(r) = rows.next()? {
        let on_machine = switches.entry(r.get(0)?).or_insert_with(none);
        let kinds = on_machine.projects.entry(r.get(1)?).or_default();
        kinds.insert(r.get(2)?, r.get(3)?);
    }
    Ok(switches)
}

fn sign_in(c: &Connection, account: &str) -> rusqlite::Result<Option<SignIn>> {
    c.query_row(
        "SELECT client_id, access_token, expires_at, refresh_token, renewed_at, problem, signed_in_as,
                sites, tools, listed_at, list_problem, identity
         FROM service_sign_ins WHERE account_id = ?1",
        [account],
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
                signed_in_as: r.get(6)?,
                sites: json(r, 7)?,
                tools: json(r, 8)?.map(Arc::new),
                listed_at: r.get(9)?,
                list_problem: r.get(10)?,
                identity: r.get(11)?,
            })
        },
    )
    .optional()
}

fn json<T: serde::de::DeserializeOwned>(r: &Row, at: usize) -> rusqlite::Result<Option<T>> {
    let text: Option<String> = r.get(at)?;
    Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
}

pub(crate) fn save_sign_in(c: &Connection, account: &str, s: &SignIn) -> rusqlite::Result<()> {
    let secret = |secret: &Option<Secret>| secret.as_ref().map(|secret| secret.0.clone());
    let sites = s.sites.as_ref().map(|sites| Value::from(sites.clone()));
    let tools = s.tools.as_ref().map(|tools| Value::from(tools.to_vec()));
    c.execute(
        "INSERT OR REPLACE INTO service_sign_ins
             (account_id, client_id, access_token, expires_at, refresh_token, renewed_at, problem,
              signed_in_as, sites, tools, listed_at, list_problem, identity)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            account,
            s.client_id,
            secret(&s.access_token),
            s.expires_at,
            secret(&s.refresh_token),
            s.renewed_at,
            s.problem,
            s.signed_in_as,
            sites.map(|sites| sites.to_string()),
            tools.map(|tools| tools.to_string()),
            s.listed_at,
            s.list_problem,
            s.identity,
        ],
    )?;
    Ok(())
}

pub(crate) fn remove_sign_in(c: &Connection, account: &str) -> rusqlite::Result<()> {
    c.execute(
        "DELETE FROM service_sign_ins WHERE account_id = ?1",
        [account],
    )?;
    c.execute(
        "DELETE FROM service_clients WHERE account_id = ?1",
        [account],
    )?;
    Ok(())
}

pub(crate) fn save_setting(
    c: &Connection,
    account: &str,
    tool: &str,
    setting: Setting,
) -> rusqlite::Result<()> {
    let setting = match setting {
        Setting::Off => "off",
        Setting::Ask => "ask",
        Setting::Allow => {
            c.execute(
                "DELETE FROM service_tools WHERE account_id = ?1 AND tool = ?2",
                [account, tool],
            )?;
            return Ok(());
        }
    };
    c.execute(
        "INSERT OR REPLACE INTO service_tools (account_id, tool, setting) VALUES (?1, ?2, ?3)",
        [account, tool, setting],
    )?;
    Ok(())
}

pub(crate) fn save_switch(
    c: &Connection,
    account: &str,
    machine: &str,
    switch: &Switch,
    starts_on: bool,
) -> rusqlite::Result<()> {
    match switch {
        Switch::Agent { agent, on } if *on == starts_on => c.execute(
            "DELETE FROM service_agents WHERE account_id = ?1 AND machine = ?2 AND agent = ?3",
            [account, machine, agent],
        )?,
        Switch::Agent { agent, on } => c.execute(
            "INSERT OR REPLACE INTO service_agents (account_id, machine, agent, is_on)
             VALUES (?1, ?2, ?3, ?4)",
            params![account, machine, agent, on],
        )?,
        Switch::Project {
            project,
            kind,
            on: None,
        } => c.execute(
            "DELETE FROM service_projects
             WHERE account_id = ?1 AND machine = ?2 AND project = ?3 AND kind = ?4",
            [account, machine, project, kind],
        )?,
        Switch::Project {
            project,
            kind,
            on: Some(on),
        } => c.execute(
            "INSERT OR REPLACE INTO service_projects (account_id, machine, project, kind, is_on)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![account, machine, project, kind, on],
        )?,
    };
    Ok(())
}

pub(crate) fn allow(c: &Connection, account: &str, allowed: &Allowed) -> rusqlite::Result<()> {
    c.execute(
        "INSERT OR IGNORE INTO service_allowed (machine, session, account_id, tool)
         VALUES (?1, ?2, ?3, ?4)",
        [&allowed.machine, &allowed.session, account, &allowed.tool],
    )?;
    Ok(())
}

pub(crate) fn clear_allowed_tool(
    c: &Connection,
    account: &str,
    tool: &str,
) -> rusqlite::Result<()> {
    c.execute(
        "DELETE FROM service_allowed WHERE account_id = ?1 AND tool = ?2",
        [account, tool],
    )?;
    Ok(())
}

pub(crate) fn clear_allowed(c: &Connection, account: &str) -> rusqlite::Result<()> {
    c.execute(
        "DELETE FROM service_allowed WHERE account_id = ?1",
        [account],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
