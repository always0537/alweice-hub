//! The tables of the services.

use std::sync::Arc;

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::Value;

use crate::secret::Secret;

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

pub(crate) fn sign_in(c: &Connection, service: &str) -> rusqlite::Result<Option<SignIn>> {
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
    Ok(())
}

/// What the user allowed for whole sessions was for the account signed in then.
pub(crate) fn clear_allowed(c: &Connection, service: &str) -> rusqlite::Result<()> {
    c.execute("DELETE FROM service_allowed WHERE service = ?1", [service])?;
    Ok(())
}

#[cfg(test)]
mod tests;
