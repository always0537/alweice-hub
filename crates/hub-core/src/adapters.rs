//! What the parts of the core need of each other, handed to them as they are made.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};

use async_trait::async_trait;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use hub_agent::session::PluginSwitches;
use hub_sessions::LaunchPlugins;

use crate::agents::{AgentChanges, ChangeError};
use crate::error::ApiError;
use crate::files::RemoteFiles;
use crate::files::view::PathStyle;
use crate::machines::forward::forward_get;
use crate::machines::{Machines, Route};
use crate::plugins::projects::ProjectPlugins;
use crate::plugins::{PlaceError, SessionPlaces};
use crate::server::AppState;
use crate::sessions::{SessionError, Sessions};

/// The files of the machines. The files are made before the machines, so it gets them once those
/// are made, before anything is served.
#[derive(Default)]
pub(crate) struct MachineFiles(OnceLock<Arc<Machines>>);

impl MachineFiles {
    pub(crate) fn connect(&self, machines: Arc<Machines>) {
        let _ = self.0.set(machines);
    }

    fn machines(&self) -> Result<&Arc<Machines>, Response> {
        self.0
            .get()
            .ok_or_else(|| ApiError::machine_not_found().into_response())
    }
}

#[async_trait]
impl RemoteFiles for MachineFiles {
    fn style_of(&self, machine: &str) -> Result<PathStyle, Response> {
        let id = machine.to_string();
        let machines = self.machines()?;
        let Some(view) = machines.get(&id) else {
            return Err(ApiError::machine_not_found().into_response());
        };
        match machines.route(&id) {
            Route::Up { .. } => Ok(PathStyle::of_os(&view.os)),
            Route::Offline => Err(ApiError::machine_offline().into_response()),
            Route::Incompatible => Err(ApiError::machine_incompatible().into_response()),
        }
    }

    async fn get(&self, machine: &str, rest: &str, extra: HeaderMap) -> Response {
        match self.machines() {
            Ok(machines) => forward_get(machines, &machine.to_string(), rest, extra).await,
            Err(refused) => refused,
        }
    }
}

/// What an agent added or removed means to the sessions, the sign-ins and the plugins. The agents
/// are made before them, so it gets the state once that is made.
#[derive(Default)]
pub(crate) struct AgentParts(OnceLock<Weak<AppState>>);

impl AgentParts {
    pub(crate) fn connect(&self, state: &Arc<AppState>) {
        let _ = self.0.set(Arc::downgrade(state));
    }

    /// `None` when the core is stopping.
    fn state(&self) -> Option<Arc<AppState>> {
        self.0.get()?.upgrade()
    }
}

#[async_trait]
impl AgentChanges for AgentParts {
    async fn removing(&self, id: &str) -> Result<(), ChangeError> {
        let state = self
            .state()
            .ok_or_else(|| change_error(SessionError::ShuttingDown))?;
        state
            .sessions
            .remove_agent(id)
            .await
            .map_err(change_error)?;
        state.sign_ins.forget(id);
        state.plugins.plugins.sync_projects();
        Ok(())
    }

    fn changed(&self) {
        if let Some(state) = self.state() {
            state.plugins.plugins.fill();
            state.plugins.plugins.sync_projects();
        }
    }
}

fn change_error(err: SessionError) -> ChangeError {
    match err {
        SessionError::Internal(detail) => ChangeError::Internal(detail),
        other => ChangeError::Refused {
            status: other.status(),
            code: other.code(),
            message: other.to_string(),
        },
    }
}

pub(crate) struct PluginSessions(pub Arc<Sessions>);

#[async_trait]
impl SessionPlaces for PluginSessions {
    async fn place_of(&self, id: &str) -> Result<(String, PathBuf), PlaceError> {
        self.0.place_of(id).await.map_err(|e| match e {
            SessionError::SessionNotFound => PlaceError::NotFound,
            SessionError::Internal(detail) => PlaceError::Internal(detail),
            // `Sessions::place_of` gives no other.
            other => PlaceError::Internal(other.to_string()),
        })
    }

    fn switches_of(&self, id: &str) -> Option<BTreeMap<String, bool>> {
        self.0.switches_of(id)
    }
}

pub(crate) struct PluginsOfLaunch(pub ProjectPlugins);

#[async_trait]
impl LaunchPlugins for PluginsOfLaunch {
    async fn for_launch(&self, agent: &str, cwd: &Path) -> Result<Option<PluginSwitches>, String> {
        self.0.for_launch(agent, cwd).await
    }
}
