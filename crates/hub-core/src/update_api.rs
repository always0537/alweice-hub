//! Updating hubs from the browser (PRD-35 C4): which machines have a newer version, and the
//! update batch the machine list shows.

use std::sync::{Mutex, MutexGuard};

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::API_VERSION;
use crate::machines::{MachineState, MachineView};
use crate::server::AppState;

#[cfg(test)]
mod tests;

/// What one `POST /api/update` set out to update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Batch {
    pub id: String,
    pub local: bool,
    pub machines: Vec<String>,
}

#[derive(Default)]
struct State {
    batch: Option<Batch>,
}

/// The update batch and what goes with it, kept in memory.
#[derive(Default)]
pub(crate) struct Updates {
    state: Mutex<State>,
}

impl Updates {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn batch(&self) -> Option<Batch> {
        self.state().batch.clone()
    }
}

/// Whether this machine is behind `latest`; never without one.
pub(crate) fn local_has_update(
    version: &str,
    latest: Option<&str>,
    is_newer: &dyn Fn(&str, &str) -> bool,
) -> bool {
    latest.is_some_and(|latest| is_newer(latest, version))
}

/// `(hasUpdate, newerThanLocal)` of a machine: its version against `latest` and against this
/// machine's. Only a connected machine's version counts; one remembered from an earlier
/// connection may be out of date.
pub(crate) fn machine_flags(
    view: &MachineView,
    version: &str,
    latest: Option<&str>,
    is_newer: &dyn Fn(&str, &str) -> bool,
) -> (bool, bool) {
    let remote = match (&view.state, &view.remote_version) {
        (MachineState::Connected, Some(remote)) => remote.as_str(),
        _ => return (false, false),
    };
    (
        latest.is_some_and(|latest| is_newer(latest, remote)),
        is_newer(remote, version),
    )
}

/// The latest version this machine knows of; reading it may touch the disk.
async fn latest(state: &AppState) -> Option<String> {
    let updater = state.config.updater.clone();
    tokio::task::spawn_blocking(move || updater.latest())
        .await
        .ok()
        .flatten()
}

/// The body of `GET /api/machines`: the PRD-33 list with the versions and updates added. They
/// stay out of `MachineView` so `machine.state` does not carry them.
pub(crate) async fn machine_list(
    state: &AppState,
    views: Vec<MachineView>,
    config_hosts: Vec<String>,
) -> Value {
    let latest = latest(state).await;
    let is_newer = |a: &str, b: &str| state.config.updater.is_newer(a, b);
    let version = state.config.hooks.version();
    let latest_ref = latest.as_deref();
    let machines: Vec<Value> = views
        .into_iter()
        .map(|view| {
            let (has_update, newer_than_local) =
                machine_flags(&view, version, latest_ref, &is_newer);
            let update = state.machines.update_of(&view.id);
            let mut fields = match serde_json::to_value(&view) {
                Ok(Value::Object(fields)) => fields,
                _ => Map::new(),
            };
            fields.insert("update".to_string(), json!(update));
            fields.insert("hasUpdate".to_string(), json!(has_update));
            fields.insert("newerThanLocal".to_string(), json!(newer_than_local));
            Value::Object(fields)
        })
        .collect();
    json!({
        "latest": latest,
        "local": {
            "version": version,
            "api": API_VERSION,
            "update": state.self_update.current(),
            "hasUpdate": local_has_update(version, latest_ref, &is_newer),
        },
        "machines": machines,
        "batch": state.updates.batch(),
        "configHosts": config_hosts,
    })
}
