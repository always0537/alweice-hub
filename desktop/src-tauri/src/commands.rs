//! The only calls the window can make (I10).

use std::sync::Arc;

use tauri::{AppHandle, Emitter, State};

use crate::shared::Shared;
use crate::state::{HubState, accepts_update};

pub const STATE_EVENT: &str = "hub://state";
const WINDOW: &str = "main";

#[tauri::command]
pub fn hub_state(shared: State<'_, Arc<Shared>>) -> HubState {
    shared.hub_state()
}

/// This build has no updater, so there is never an update to start.
#[tauri::command]
pub fn hub_update(shared: State<'_, Arc<Shared>>) {
    let state = shared.hub_state();
    if !accepts_update(state.update.as_ref()) {
        shared.log("update: ignored, no update available");
    }
}

/// Sends the current state to the window, if it is open.
pub fn emit_state(app: &AppHandle, shared: &Shared) {
    let _ = app.emit_to(WINDOW, STATE_EVENT, shared.hub_state());
}
