//! The tables of the services.

use rusqlite::{Connection, OptionalExtension, params};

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
