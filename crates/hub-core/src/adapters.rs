//! What the parts of the core need of each other, handed to them as they are made.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};

use async_trait::async_trait;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use hub_agent::quota::mask;
use hub_agent::session::{self, PluginSwitches};
use hub_base::log::Log;
use hub_base::tool::{Approved, Asker, Called, Decision, GivenService, Place, ToolDef, ToolSource};
use hub_machines::service_tools::{ServiceCalls, ServiceTools};
use hub_services::Services;
use hub_sessions::LaunchPlugins;
use serde_json::Value;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::sync::watch;

use crate::agents::{AgentChanges, ChangeError};
use crate::error::ApiError;
use crate::files::RemoteFiles;
use crate::files::view::PathStyle;
use crate::machines::forward::forward_get;
use crate::machines::{Machines, Route};
use crate::messages::{Delivered, InboxError, Mail, MailFrom, Messages, Reachable, SessionInbox};
use crate::plugins::projects::ProjectPlugins;
use crate::plugins::{PlaceError, SessionPlaces};
use crate::push::{self, SessionNotes};
use crate::rules::path_rules;
use crate::server::AppState;
use crate::sessions::{self, Caller, SessionError, Sessions};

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
            Ok(machines) => {
                forward_get(path_rules(), machines, &machine.to_string(), rest, extra).await
            }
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

/// The tools of the services for the sessions on this machine. Those of another Hub's have the ones
/// it gave, and their calls go to it: its user decides about them, not this one's.
pub(crate) struct ToolsOfServices {
    /// Weak: the sessions hold this.
    pub sessions: Weak<Sessions>,
    pub services: Services,
    pub elsewhere: Arc<ServiceTools>,
    pub messages: Arc<Messages>,
    pub log: Log,
    /// Goes up with those of `services` and of `elsewhere` ([`changes_of_both`]).
    pub changes: watch::Receiver<u64>,
}

/// A number that goes up when either of the two does.
pub(crate) fn changes_of_both(
    mut one: watch::Receiver<u64>,
    mut other: watch::Receiver<u64>,
) -> watch::Receiver<u64> {
    let (sender, both) = watch::channel(0);
    tokio::spawn(async move {
        loop {
            let changed = tokio::select! {
                changed = one.changed() => changed,
                changed = other.changed() => changed,
            };
            if changed.is_err() {
                return;
            }
            sender.send_modify(|changes| *changes += 1);
        }
    });
    both
}

/// What this machine is called where the services keep what the user allowed.
const HERE: &str = "local";

impl ToolsOfServices {
    /// The tools of the list `number` for `asker`, whose session another Hub starts.
    async fn given(&self, asker: &Asker, number: &str) -> Vec<ToolDef> {
        let Some(services) = self.elsewhere.list(number) else {
            self.log.error(&format!(
                "Session {} starts without the tools of the services: the list {number} the Hub \
                 that starts it gave is not known",
                asker.session
            ));
            return Vec::new();
        };
        // By the list, not by what this Hub has set: the switches are the owner's.
        let by_project = services.iter().any(|s| !s.switches.projects.is_empty());
        let place = if by_project {
            self.place(asker).await
        } else {
            without_project(asker)
        };
        let on = services.iter().filter(|s| s.switches.is_on(&place));
        on.flat_map(|service| service.tools.clone()).collect()
    }

    fn is_own(&self, session: &str) -> bool {
        let sessions = self.sessions.upgrade();
        sessions.is_some_and(|sessions| sessions.is_owner(session, &Caller::Here))
    }

    /// Where `asker` works now: a folder may become part of another project while its agent runs.
    async fn place(&self, asker: &Asker) -> Place {
        Place {
            project: self.project_of(&asker.cwd).await,
            ..without_project(asker)
        }
    }

    async fn project_of(&self, cwd: &Path) -> Option<String> {
        let folders = self.sessions.upgrade()?.folders().clone();
        match folders.project_of(cwd).await {
            Ok(project) => Some(project.key),
            Err(why) => {
                self.log.error(&format!(
                    "An agent has the services as they are set for it alone, not for its project, \
                     as git cannot be read: {}",
                    mask(&why)
                ));
                None
            }
        }
    }
}

fn without_project(asker: &Asker) -> Place {
    Place {
        agent: asker.agent.clone(),
        kind: asker.kind.clone(),
        project: None,
    }
}

#[async_trait]
impl ToolSource for ToolsOfServices {
    async fn tools(&self, asker: &Asker, from: Option<&str>) -> Vec<ToolDef> {
        if !self.is_own(&asker.session) {
            return match from {
                Some(number) => self.given(asker, number).await,
                None => Vec::new(),
            };
        }
        // Git is asked about a folder that is not followed yet: starting takes no longer for it when
        // no project has anything set.
        let place = if self.services.has_project_switches(HERE) {
            self.place(asker).await
        } else {
            without_project(asker)
        };
        self.services.tools(HERE, &place)
    }

    async fn call(
        &self,
        asker: &Asker,
        tool: &str,
        args: Value,
        approved: Option<Approved>,
    ) -> Called {
        let session = &asker.session;
        // Also while no project has anything set: the first may be set while this call is on its way.
        // Before looking at whose session it is, as that may change while git is asked.
        let place = self.place(asker).await;
        if !self.is_own(session) {
            let owner = &self.messages;
            return owner
                .call_service(session, &place, tool, args, approved)
                .await;
        }
        let services = &self.services;
        services
            .call_as(HERE, session, &place, tool, args, approved)
            .await
    }

    async fn decide(&self, asker: &Asker, tool: &str) -> Decision {
        let session = &asker.session;
        let place = self.place(asker).await;
        if self.is_own(session) {
            self.services.decide(HERE, session, &place, tool)
        } else {
            self.messages.decide_service(session, &place, tool).await
        }
    }

    fn changed(&self) -> watch::Receiver<u64> {
        let mut changes = self.changes.clone();
        changes.mark_unchanged();
        changes
    }
}

/// The services as this Hub's sessions on other machines use them.
pub(crate) struct ServicesForMachines(pub Services);

#[async_trait]
impl ServiceCalls for ServicesForMachines {
    fn tools(&self, machine: &str) -> Vec<GivenService> {
        self.0.given(machine)
    }

    async fn call(
        &self,
        machine: &str,
        session: &str,
        from: &Place,
        tool: &str,
        args: Value,
        approved: Option<Approved>,
    ) -> Called {
        self.0
            .call_as(machine, session, from, tool, args, approved)
            .await
    }

    async fn decide(&self, machine: &str, session: &str, from: &Place, tool: &str) -> Decision {
        self.0.decide(machine, session, from, tool)
    }

    fn changed(&self) -> watch::Receiver<u64> {
        self.0.changed()
    }
}

struct NotesOfSessions {
    /// Weak: the sessions hold the sender of their notices, and must not be kept by who reads them.
    sessions: Weak<Sessions>,
    stopping: watch::Receiver<bool>,
}

#[async_trait]
impl SessionNotes for NotesOfSessions {
    async fn title_of(&self, id: &str) -> Result<Option<String>, String> {
        let sessions = self.sessions.upgrade();
        let sessions = sessions.ok_or_else(|| SessionError::ShuttingDown.to_string())?;
        sessions.title_of(id).await.map_err(|e| e.to_string())
    }

    fn stopping(&self) -> watch::Receiver<bool> {
        self.stopping.clone()
    }
}

/// What the push notifier needs of `sessions`: their `notices` as it takes them, and what it asks
/// of them. The task that hands the notices on ends when the core stops or the sessions are gone.
/// Not over the bus, which cuts off who falls behind: a notice would be lost.
pub(crate) fn notices_for_push(
    sessions: &Arc<Sessions>,
    mut notices: UnboundedReceiver<sessions::Notice>,
) -> (Arc<dyn SessionNotes>, UnboundedReceiver<push::Notice>) {
    let notes: Arc<dyn SessionNotes> = Arc::new(NotesOfSessions {
        sessions: Arc::downgrade(sessions),
        stopping: sessions.stopping(),
    });
    let (sender, receiver) = unbounded_channel();
    let sessions = Arc::downgrade(sessions);
    // The notifier holds the notes weakly: they are gone once this task ends.
    let kept = notes.clone();
    tokio::spawn(async move {
        let mut stopping = kept.stopping();
        loop {
            let notice = tokio::select! {
                notice = notices.recv() => notice,
                _ = stopping.wait_for(|stopping| *stopping) => return,
            };
            let Some(notice) = notice else {
                return;
            };
            if sessions.strong_count() == 0 || sender.send(push_notice(notice)).is_err() {
                return;
            }
        }
    });
    (notes, receiver)
}

fn push_notice(notice: sessions::Notice) -> push::Notice {
    push::Notice {
        own: notice.is_own(),
        session: notice.session,
        kind: match notice.kind {
            sessions::NoticeKind::NeedsYou => push::NoticeKind::NeedsYou,
            sessions::NoticeKind::Done => push::NoticeKind::Done,
            sessions::NoticeKind::Failed => push::NoticeKind::Failed,
        },
        owner: notice.owner,
    }
}

/// The sessions as the messages use them; without them the core is stopping.
pub(crate) struct SessionMails(pub Weak<Sessions>);

impl SessionMails {
    fn sessions(&self) -> Result<Arc<Sessions>, InboxError> {
        self.0.upgrade().ok_or(InboxError::ShuttingDown)
    }
}

#[async_trait]
impl SessionInbox for SessionMails {
    async fn owner_elsewhere(&self, id: &str) -> Option<String> {
        self.sessions().ok()?.owner_elsewhere(id).await
    }

    async fn reachable(&self) -> Result<Vec<Reachable>, InboxError> {
        let sessions = self.sessions()?.reachable().await.map_err(inbox_error)?;
        Ok(sessions
            .into_iter()
            .map(|s| Reachable {
                id: s.id,
                title: s.title,
                agent_name: s.agent_name,
                cwd: s.cwd,
                updated_at: s.updated_at,
                running: s.running,
            })
            .collect())
    }

    async fn deliver(&self, id: &str, mail: Mail) -> Result<(), InboxError> {
        let sessions = self.sessions()?;
        sessions
            .deliver(id, session_mail(mail))
            .await
            .map_err(inbox_error)
    }

    async fn deliver_as(&self, id: &str, mail: Mail, caller: Caller) -> Delivered {
        let sessions = match self.sessions() {
            Ok(sessions) => sessions,
            Err(e) => return (Err(e), None),
        };
        let (result, launch) = sessions.deliver_as(id, session_mail(mail), caller).await;
        (result.map_err(inbox_error), launch)
    }

    fn is_owner(&self, id: &str, caller: &Caller) -> bool {
        self.sessions()
            .is_ok_and(|sessions| sessions.is_owner(id, caller))
    }
}

fn session_mail(mail: Mail) -> session::Mail {
    let MailFrom {
        session,
        title,
        agent,
        machine,
    } = mail.from;
    session::Mail {
        from: session::MailFrom {
            session,
            title,
            agent,
            machine,
        },
        text: mail.text,
    }
}

fn inbox_error(err: SessionError) -> InboxError {
    match err {
        SessionError::SessionNotFound => InboxError::SessionNotFound,
        SessionError::SessionEnded => InboxError::SessionEnded,
        SessionError::StartedElsewhere => InboxError::StartedElsewhere,
        SessionError::ShuttingDown => InboxError::ShuttingDown,
        SessionError::Internal(detail) => InboxError::Internal(detail),
        other => InboxError::Refused {
            status: other.status(),
            code: other.code(),
            message: other.to_string(),
        },
    }
}
