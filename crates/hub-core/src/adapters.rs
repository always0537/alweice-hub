use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};

use async_trait::async_trait;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use hub_agent::quota::mask;
use hub_agent::session::{self, PluginSwitches, Variables};
use hub_base::log::Log;
use hub_folders::Folders;
use hub_live::still_working::StillWorking;
use hub_live::tool::{Approved, Asker, Called, Decision, GivenAccount, Place, ToolDef, ToolSource};
use hub_machines::self_update::SessionsForUpdate;
use hub_machines::service_tools::{ServiceCalls, ServiceTools};
use hub_pulls::CallError;
use hub_schedules::FoldersHere;
use hub_schedules::scripts::AgentVariables;
use hub_services::{ServiceError, Services, SignedInAccount};
use hub_sessions::LaunchPlugins;
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::sync::watch;

use crate::agents::{AgentChanges, AgentsState, ChangeError};
use crate::error::ApiError;
use crate::files::view::PathStyle;
use crate::files::{FilesState, RemoteFiles};
use crate::machines::forward::forward_get;
use crate::machines::{Machines, Route, ScriptVariables};
use crate::messages::{Delivered, InboxError, Mail, MailFrom, Messages, SessionInbox};
use crate::plugins::projects::ProjectPlugins;
use crate::plugins::{PlaceError, SessionPlaces};
use crate::push::{self, SessionNotes};
use crate::rules::path_rules;
use crate::server::AppState;
use crate::sessions::{self, Caller, SessionError, Sessions};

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

pub(crate) struct FoldersToCheck(pub FilesState);

#[async_trait]
impl FoldersHere for FoldersToCheck {
    async fn check(&self, folder: &str) -> Result<String, String> {
        let checked = self.0.check_dir(folder).await;
        let folder = checked.map_err(|e| e.message)?;
        Ok(folder.to_string_lossy().into_owned())
    }
}

pub(crate) struct VariablesOfAgents(pub Weak<Sessions>);

#[async_trait]
impl AgentVariables for VariablesOfAgents {
    async fn of(&self, agent: &str) -> Result<Variables, String> {
        let sessions = self.0.upgrade().ok_or("The Hub is stopping.")?;
        sessions.variables_of(agent).await
    }
}

pub(crate) struct VariablesForScripts {
    pub agents: Arc<AgentParts>,
    pub sessions: Weak<Sessions>,
}

#[async_trait]
impl ScriptVariables for VariablesForScripts {
    async fn of_the_default_agent(&self) -> Result<BTreeMap<String, String>, String> {
        const STOPPING: &str = "The Hub is stopping.";
        let agents = self.agents.agents().ok_or(STOPPING)?;
        let default = agents.default_id().await;
        let default = default.map_err(|_| "The default agent can't be read.")?;
        let Some(agent) = default else {
            return Ok(BTreeMap::new());
        };
        let sessions = self.sessions.upgrade().ok_or(STOPPING)?;
        Ok(sessions.variables_of(&agent).await?.0)
    }
}

#[derive(Default)]
pub(crate) struct AgentParts(OnceLock<Weak<AppState>>);

impl AgentParts {
    pub(crate) fn connect(&self, state: &Arc<AppState>) {
        let _ = self.0.set(Arc::downgrade(state));
    }

    fn state(&self) -> Option<Arc<AppState>> {
        self.0.get()?.upgrade()
    }

    pub(crate) fn agents(&self) -> Option<AgentsState> {
        Some(self.state()?.agents.clone())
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

    fn renamed(&self, id: &str, name: &str) {
        if let Some(state) = self.state() {
            let data = json!({ "id": id, "name": name });
            state.env.bus.publish("agent.renamed", None, data);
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

pub(crate) struct ToolsOfServices {
    pub sessions: Weak<Sessions>,
    pub services: Services,
    pub elsewhere: Arc<ServiceTools>,
    pub messages: Arc<Messages>,
    pub log: Log,
    pub changes: watch::Receiver<u64>,
}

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

const HERE: &str = "local";

impl ToolsOfServices {
    async fn given(&self, asker: &Asker, from: Option<&str>) -> Vec<ToolDef> {
        let services = self.elsewhere.given(&asker.session, from);
        let by_project = services.iter().any(|s| !s.switches.projects.is_empty());
        let place = self.places().at_start(asker, by_project).await;
        let on = services.iter().filter(|s| s.switches.is_on(&place));
        on.flat_map(|service| service.tools.clone()).collect()
    }

    fn is_own(&self, session: &str) -> bool {
        let sessions = self.sessions.upgrade();
        sessions.is_some_and(|sessions| sessions.is_owner(session, &Caller::Here))
    }

    fn places(&self) -> Places<'_> {
        let sessions = self.sessions.upgrade();
        Places {
            folders: sessions.map(|sessions| sessions.folders().clone()),
            log: &self.log,
        }
    }
}

struct Places<'a> {
    folders: Option<Arc<Folders>>,
    log: &'a Log,
}

impl Places<'_> {
    async fn at_start(&self, asker: &Asker, by_project: bool) -> Place {
        if by_project {
            self.of(asker).await
        } else {
            without_project(asker)
        }
    }

    async fn of(&self, asker: &Asker) -> Place {
        Place {
            project: self.project_of(&asker.cwd).await,
            ..without_project(asker)
        }
    }

    async fn project_of(&self, cwd: &Path) -> Option<String> {
        match self.folders.as_ref()?.project_of(cwd).await {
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
            return self.given(asker, from).await;
        }
        let by_project = self.services.has_project_switches(HERE);
        let place = self.places().at_start(asker, by_project).await;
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
        let place = self.places().of(asker).await;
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
        let place = self.places().of(asker).await;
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

pub(crate) struct ServicesForMachines(pub Services);

#[async_trait]
impl ServiceCalls for ServicesForMachines {
    fn tools(&self, machine: &str) -> Vec<GivenAccount> {
        let mut given = self.0.given(machine);
        let is_first = |given: &GivenAccount| {
            self.0.first_account(&given.service).as_ref() == Some(&given.account.id)
        };
        given.retain(is_first);
        given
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

pub(crate) struct ServicesForPulls(pub Services);

impl ServicesForPulls {
    fn account(&self, service: &str) -> Result<String, CallError> {
        let account = self.0.first_account(service);
        account.ok_or(CallError::NotConnected)
    }
}

fn call_error(error: ServiceError) -> CallError {
    match error {
        ServiceError::NotConnected | ServiceError::SignInAgain => CallError::NotConnected,
        ServiceError::Unreachable(reason) => CallError::Unreachable(reason.to_string()),
        ServiceError::Refused { status, said } => CallError::Refused { status, said },
        ServiceError::Unknown => CallError::Unknown,
    }
}

fn number_among_all(sign_in: &SignedInAccount) -> u64 {
    let mut hasher = DefaultHasher::new();
    (&sign_in.id, sign_in.number).hash(&mut hasher);
    hasher.finish()
}

#[async_trait]
impl hub_pulls::ServiceCalls for ServicesForPulls {
    fn sign_in(&self, service: &str) -> Option<u64> {
        let account = self.0.first_account(service)?;
        let mut sign_ins = self.0.sign_ins(service).into_iter();
        let sign_in = sign_ins.find(|sign_in| sign_in.id == account)?;
        Some(number_among_all(&sign_in))
    }

    async fn call(&self, service: &str, tool: &str, args: Value) -> Result<Value, CallError> {
        let account = self.account(service)?;
        let result = self.0.call(&account, tool, args).await;
        let result = result.map_err(call_error)?;
        Ok(json!({ "content": result.content, "isError": result.is_error }))
    }

    async fn send(
        &self,
        service: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, CallError> {
        let account = self.account(service)?;
        let answer = self.0.send(&account, path, body).await;
        answer.map_err(call_error)
    }

    fn changed(&self) -> watch::Receiver<u64> {
        self.0.changed()
    }
}

struct NotesOfSessions {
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
        by_user: notice.by_user,
        again: notice.again,
        quota_until: notice.quota_until,
    }
}

pub(crate) struct SessionsToStop(pub Weak<Sessions>);

#[async_trait]
impl SessionsForUpdate for SessionsToStop {
    async fn ask_to_stop(&self) {
        if let Some(sessions) = self.0.upgrade() {
            sessions.ask_to_stop().await;
        }
    }

    fn waiting(&self) -> watch::Receiver<Vec<StillWorking>> {
        match self.0.upgrade() {
            Some(sessions) => sessions.waiting(),
            None => watch::channel(Vec::new()).1,
        }
    }

    async fn go_on(&self) {
        if let Some(sessions) = self.0.upgrade() {
            sessions.go_on().await;
        }
    }
}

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
    let from = session::MailFrom {
        session,
        title,
        agent,
        machine,
    };
    session::Mail::new(from, mail.text)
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

#[cfg(test)]
mod tests;
