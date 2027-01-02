use std::ffi::OsString;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
#[cfg(feature = "test-hooks")]
use std::sync::Weak;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::http::{Method, Uri};
use axum::response::Response;
use futures_util::future::BoxFuture;
use hub_agent::{AgentEnv, Kinds};
pub(crate) use hub_base::Db;
use hub_base::bus::Bus;
pub use hub_base::paths::BODY_LIMIT;
use hub_base::paths::PathRules;
use hub_base::stop::{StopReason, StopRequest};
pub use hub_base::web::CSP;
use hub_base::web::layers;
use hub_base::{BaseHooks, PartEnv};
use hub_live::tool::AgentTool;
use hub_machines::MachinesState;
use hub_platform::pty::PtyHost;
use hub_teams::TeamsState;
use hub_terminals::Terminals;
use rusqlite::Connection;
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;

use crate::adapters::{
    AgentParts, FoldersToCheck, MachineFiles, PluginSessions, PluginsOfLaunch, ServicesForMachines,
    ServicesForPulls, SessionMails, SessionsToStop, ToolsOfServices, VariablesForScripts,
    VariablesOfAgents, changes_of_both, notices_for_push,
};
use crate::agent_mcp::AgentMcp;
use crate::agents;
use crate::auth::{self, AuthState};
use crate::clock::Clock;
use crate::config::{CoreConfig, ProxyOrigin};
use crate::files;
#[cfg(feature = "test-hooks")]
use crate::files::FilesState;
use crate::licenses;
use crate::lock;
use crate::log::Log;
use crate::machines::Machines;
use crate::machines::relay::Relay;
use crate::messages::{ListSessions, SendMessage};
use crate::passkey;
#[cfg(feature = "test-hooks")]
pub use crate::plugins::service::PluginDrivers;
use crate::plugins::{self, PluginsState};
use crate::rules::path_rules;
use crate::self_update::Updater;
use crate::sessions::Sessions;
use crate::sign_ins::SignIns;
use crate::team_sessions::SessionsHere;
use crate::transfers::TransfersState;
use crate::web::WebFiles;
use hub_base::view_pass;
use hub_sessions::sessions::Installing;

/// Windows allows about 5 s after the console window is closed.
const STOP_GRACE: Duration = Duration::from_secs(2);

pub struct ServerConfig {
    pub data_dir: PathBuf,
    pub web_dir: PathBuf,
    pub token: String,
    pub clock: Arc<dyn Clock>,
    pub home: Option<PathBuf>,
    pub search_path: Option<OsString>,
    pub hooks: TestHooks,
    pub proxy_origins: Vec<ProxyOrigin>,
    pub askpass_exe: PathBuf,
    pub updater: Arc<dyn Updater>,
    pub pty: Arc<dyn PtyHost>,
    pub computer_name: String,
    pub licenses: &'static str,
}

impl ServerConfig {
    fn core(&self) -> CoreConfig {
        CoreConfig {
            home: self.home.clone(),
            data_dir: self.data_dir.clone(),
            clock: self.clock.clone(),
            token: self.token.clone(),
            proxy_origins: self.proxy_origins.clone(),
            askpass_exe: self.askpass_exe.clone(),
            computer_name: self.computer_name.clone(),
            search_path: self.search_path.clone(),
        }
    }

    pub(crate) fn agent_env(&self) -> Option<AgentEnv> {
        let home = self.home.clone()?;
        Some(AgentEnv {
            home,
            search_path: self
                .search_path
                .clone()
                .or_else(|| std::env::var_os("PATH")),
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct TestHooks {
    pub base: BaseHooks,
    pub files: hub_files::Hooks,
    pub folders: hub_folders::Hooks,
    pub plugins: hub_plugins::Hooks,
    pub pulls: hub_pulls::Hooks,
    pub schedules: hub_schedules::Hooks,
    pub services: hub_services::Hooks,
    pub sessions: hub_sessions::Hooks,
    pub machines: hub_machines::Hooks,
    pub teams: hub_teams::Hooks,
    pub terminals: hub_terminals::Hooks,
    pub transfers: hub_transfers::Hooks,
}

pub struct AppState {
    pub(crate) config: ServerConfig,
    pub(crate) web: WebFiles,
    pub(crate) env: PartEnv,
    pub(crate) rules: PathRules,
    pub(crate) agents: agents::AgentsState,
    pub(crate) sessions: Arc<Sessions>,
    pub(crate) machines_part: MachinesState,
    pub(crate) transfers: TransfersState,
    pub(crate) sign_ins: SignIns,
    pub(crate) plugins: PluginsState,
}

impl AppState {
    pub fn config(&self) -> &ServerConfig {
        &self.config
    }
}

async fn fallback(State(state): State<Arc<AppState>>, method: Method, uri: Uri) -> Response {
    state.web.respond(&method, uri.path()).await
}

#[cfg(test)]
pub(crate) fn body_limit_of(path: &str) -> usize {
    path_rules().limit_of_request(path)
}

pub(crate) fn router(state: Arc<AppState>, parts: Router) -> Router {
    let routes = Router::new()
        .merge(passkey::routes(state.env.auth.clone()))
        .merge(licenses::routes(state.config.licenses))
        .merge(parts)
        .merge(auth::routes(state.env.auth.clone()))
        .merge(lock::routes(state.env.auth.clone()))
        .merge(view_pass::routes(
            state.env.auth.clone(),
            state.rules.clone(),
        ));
    let auth = state.env.auth.clone();
    let hang = state.config.hooks.base.hang();
    let rules = state.rules.clone();
    let web = Router::new().fallback(fallback).with_state(state);
    layers(routes, auth, rules, hang, Some(web))
}

pub struct RunningServer {
    addr: SocketAddr,
    web_found: bool,
    stop: Option<oneshot::Sender<()>>,
    stop_requested: watch::Receiver<Option<StopRequest>>,
    closing: watch::Sender<bool>,
    #[cfg(feature = "test-hooks")]
    files: FilesState,
    sessions: Arc<Sessions>,
    teams: TeamsState,
    terminals: Arc<Terminals>,
    agent_mcp: Arc<AgentMcp>,
    machines: MachinesState,
    #[cfg(feature = "test-hooks")]
    transfers: Weak<crate::transfers::TransfersInner>,
    stop_transfers: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    stop_machines: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    stop_sessions: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    stop_folders: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    stop_plugins: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    stop_services: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    stop_pulls: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    stop_teams: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    stop_schedules: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    stop_terminals: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    task: JoinHandle<io::Result<()>>,
}

impl RunningServer {
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn web_found(&self) -> bool {
        self.web_found
    }

    pub fn stop_requested(&self) -> impl Future<Output = Option<StopReason>> + Send + 'static {
        let mut rx = self.stop_requested.clone();
        async move {
            let asked = rx.wait_for(Option::is_some).await.ok()?;
            asked.as_ref()?.reason
        }
    }

    pub fn sessions(&self) -> Arc<Sessions> {
        self.sessions.clone()
    }

    pub fn teams(&self) -> TeamsState {
        self.teams.clone()
    }

    pub fn terminals(&self) -> Arc<Terminals> {
        self.terminals.clone()
    }

    pub fn agent_mcp(&self) -> Arc<AgentMcp> {
        self.agent_mcp.clone()
    }

    pub fn machines(&self) -> Arc<Machines> {
        self.machines.machines.clone()
    }

    pub fn relay(&self) -> Relay {
        self.machines.relay()
    }

    #[cfg(feature = "test-hooks")]
    pub async fn data_request_for_test(
        &self,
        id: &str,
        method: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<(u16, Vec<u8>, u16), String> {
        let links = &self.machines.datalinks;
        links.request_for_test(id, method, path, body).await
    }

    #[cfg(feature = "test-hooks")]
    pub fn relays(&self) -> usize {
        self.machines.relays()
    }

    #[cfg(feature = "test-hooks")]
    pub fn browsers(&self) -> usize {
        self.machines.browsers()
    }

    #[cfg(feature = "test-hooks")]
    pub fn watched_dirs(&self) -> usize {
        self.files.watched_dirs()
    }

    #[cfg(feature = "test-hooks")]
    pub fn transfer_parts_kept(&self) -> usize {
        self.files.transfer_parts_kept()
    }

    #[cfg(feature = "test-hooks")]
    pub async fn run_transfer_for_test(
        &self,
        op: &str,
        from: &str,
        paths: Vec<String>,
        to: &str,
        dest: &str,
        no_trash: Option<&str>,
    ) -> String {
        let Some(state) = TransfersState::upgrade(&self.transfers) else {
            return "the core stopped".to_string();
        };
        state
            .run_transfer(op, from, paths, to, dest, no_trash)
            .await
    }

    #[cfg(feature = "test-hooks")]
    pub async fn transfer_write_for_test(
        &self,
        m: &str,
        id: &str,
        dest: &str,
        offset: u64,
        len: u64,
        body: Vec<u8>,
    ) -> String {
        let Some(state) = TransfersState::upgrade(&self.transfers) else {
            return "the core stopped".to_string();
        };
        state.transfer_write(m, id, dest, offset, len, body).await
    }

    #[cfg(feature = "test-hooks")]
    pub async fn notify_stuck_for_test(&self, id: &str) {
        if let Some(state) = TransfersState::upgrade(&self.transfers) {
            state.notify_stuck_for_test(id).await;
        }
    }

    pub async fn stop(mut self) -> io::Result<()> {
        self.machines.hub_stops();
        let stop_transfers = self.stop_transfers.into_inner();
        let stop_transfers = stop_transfers.unwrap_or_else(|p| p.into_inner());
        stop_transfers().await;
        self.closing.send_replace(true);
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        self.machines.shutdown_links().await;
        let stop_machines = self.stop_machines.into_inner();
        let stop_machines = stop_machines.unwrap_or_else(|p| p.into_inner());
        let stop_sessions = self.stop_sessions.into_inner();
        let stop_sessions = stop_sessions.unwrap_or_else(|p| p.into_inner());
        let stop_folders = self.stop_folders.into_inner();
        let stop_folders = stop_folders.unwrap_or_else(|p| p.into_inner());
        let stop_plugins = self.stop_plugins.into_inner();
        let stop_plugins = stop_plugins.unwrap_or_else(|p| p.into_inner());
        let stop_services = self.stop_services.into_inner();
        let stop_services = stop_services.unwrap_or_else(|p| p.into_inner());
        let stop_teams = self.stop_teams.into_inner();
        let stop_teams = stop_teams.unwrap_or_else(|p| p.into_inner());
        let stop_schedules = self.stop_schedules.into_inner();
        let stop_schedules = stop_schedules.unwrap_or_else(|p| p.into_inner());
        let stop_terminals = self.stop_terminals.into_inner();
        let stop_terminals = stop_terminals.unwrap_or_else(|p| p.into_inner());
        let stop_pulls = self.stop_pulls.into_inner();
        let stop_pulls = stop_pulls.unwrap_or_else(|p| p.into_inner());
        let (served, (), (), (), (), (), (), (), (), ()) = tokio::join!(
            tokio::time::timeout(STOP_GRACE, &mut self.task),
            stop_machines(),
            stop_sessions(),
            stop_folders(),
            stop_plugins(),
            // A sign-in cut off while it is renewed would be lost.
            stop_services(),
            stop_pulls(),
            stop_teams(),
            stop_schedules(),
            stop_terminals()
        );
        match served {
            Ok(Ok(result)) => result,
            Ok(Err(e)) => Err(io::Error::other(e)),
            Err(_) => {
                self.task.abort();
                Ok(())
            }
        }
    }
}

fn installing_by(updater: &Arc<dyn Updater>) -> Installing {
    let updater = updater.clone();
    Arc::new(move || updater.installing())
}

pub async fn serve(
    listener: TcpListener,
    conn: Connection,
    config: ServerConfig,
) -> io::Result<RunningServer> {
    let addr = listener.local_addr()?;
    let web = WebFiles::new(&config.web_dir);
    let web_found = web.found();
    let (stop_tx, stop_requested) = watch::channel(None);
    let stop_tx = Arc::new(stop_tx);
    let (closing, closing_rx) = watch::channel(false);
    let log = Log::new(&config.data_dir);
    let db = Db::new(conn);
    let bus = Arc::new(Bus::new());
    if let Some(capacity) = config.hooks.base.events_capacity() {
        bus.set_capacity(capacity);
    }
    let auth = AuthState::new(
        addr.port(),
        config.core(),
        db.clone(),
        log.clone(),
        config.hooks.base.clone(),
    );
    let env = PartEnv {
        config: config.core(),
        db: db.clone(),
        clock: config.clock.clone(),
        log: log.clone(),
        bus: bus.clone(),
        closing: closing_rx.clone(),
        stop_requested: stop_tx.clone(),
        auth: auth.clone(),
        hooks: config.hooks.base.clone(),
    };
    let (notices_tx, notices) = tokio::sync::mpsc::unbounded_channel();
    let kinds = Kinds::new(hub_agent::adapters::ALL);
    let remote = Arc::new(MachineFiles::default());
    let files = files::assemble(
        &env,
        files::Deps {
            remote: remote.clone(),
        },
        config.hooks.files.clone(),
    )
    .await
    .map_err(io::Error::other)?;
    let agent_parts = Arc::new(AgentParts::default());
    let agents = agents::assemble(
        &env,
        agents::Deps {
            kinds: kinds.clone(),
            agent_env: config.agent_env(),
            changes: agent_parts.clone(),
        },
        (),
    )
    .await
    .map_err(io::Error::other)?;
    let (browsers_tx, browsers) = watch::channel(0);
    let machines_part = hub_machines::assemble(
        &env,
        hub_machines::Deps {
            rules: path_rules().clone(),
            updater: config.updater.clone(),
            browsers: browsers_tx,
        },
        config.hooks.machines.clone(),
    )
    .await
    .map_err(io::Error::other)?;
    let machines = machines_part.state.machines.clone();
    let messages = machines_part.state.messages.clone();
    remote.connect(machines.clone());
    let teams = hub_teams::assemble(
        &env,
        hub_teams::Deps {
            machines: machines_part.state.clone(),
        },
        config.hooks.teams.clone(),
    )
    .await
    .map_err(io::Error::other)?;
    let (schedule_notices_tx, schedule_notices) = tokio::sync::mpsc::unbounded_channel();
    let schedules = hub_schedules::assemble(
        &env,
        hub_schedules::Deps {
            machines: machines_part.state.clone(),
            teams: teams.state.clone(),
            folders: Arc::new(FoldersToCheck(files.state.clone())),
            notices: schedule_notices_tx,
        },
        config.hooks.schedules.clone(),
    )
    .await
    .map_err(io::Error::other)?;
    machines_part
        .state
        .set_owner_tools(schedules.state.owner_tools());
    let mut tools: Vec<Arc<dyn AgentTool>> = vec![
        Arc::new(ListSessions(messages.clone())),
        Arc::new(SendMessage(messages.clone())),
    ];
    tools.extend(teams.state.tools(&messages));
    tools.extend(schedules.state.tools(&messages));
    let sessions_part = hub_sessions::assemble(
        &env,
        hub_sessions::Deps {
            kinds: kinds.clone(),
            agent_env: config.agent_env(),
            files: files.state.clone(),
            tools,
            browsers,
            notices: Some(notices_tx),
            installing: installing_by(&config.updater),
        },
        config.hooks.sessions.clone(),
    )
    .await
    .map_err(io::Error::other)?;
    let sessions = sessions_part.state.sessions.clone();
    let folders = hub_folders::assemble(
        &env,
        hub_folders::Deps {
            folders: sessions.folders().clone(),
        },
        config.hooks.folders.clone(),
    )
    .await
    .map_err(io::Error::other)?;
    schedules
        .state
        .scripts()
        .set_variables(Arc::new(VariablesOfAgents(Arc::downgrade(&sessions))));
    machines_part
        .state
        .set_script_variables(Arc::new(VariablesForScripts {
            agents: agent_parts.clone(),
            sessions: Arc::downgrade(&sessions),
        }));
    let inbox = SessionMails(Arc::downgrade(&sessions));
    machines_part.state.set_inbox(Arc::new(inbox));
    let to_stop = SessionsToStop(Arc::downgrade(&sessions));
    machines_part
        .state
        .set_sessions_for_update(Arc::new(to_stop));
    teams.state.start(Arc::new(SessionsHere {
        sessions: Arc::downgrade(&sessions),
        agents: agent_parts.clone(),
        log: env.log.clone(),
    }));
    let (notes, notices) = notices_for_push(&sessions, notices);
    let (plugin_notices_tx, plugin_notices) = tokio::sync::mpsc::unbounded_channel();
    machines_part
        .state
        .set_notes(&notes, notices, plugin_notices, schedule_notices);
    let plugins = plugins::assemble(
        &env,
        plugins::Deps {
            kinds: kinds.clone(),
            agent_env: config.agent_env(),
            folders: sessions.folders().clone(),
            places: Arc::new(PluginSessions(sessions.clone())),
            notices: plugin_notices_tx,
        },
        config.hooks.plugins.clone(),
    )
    .await
    .map_err(io::Error::other)?;
    sessions.set_launch_plugins(Arc::new(PluginsOfLaunch(
        plugins.state.project_plugins.clone(),
    )));
    let services =
        hub_services::assemble(&env, hub_services::Deps {}, config.hooks.services.clone())
            .await
            .map_err(io::Error::other)?;
    sessions_part
        .state
        .set_tool_source(Arc::new(ToolsOfServices {
            sessions: Arc::downgrade(&sessions),
            services: services.state.services.clone(),
            elsewhere: machines_part.state.services.clone(),
            messages,
            log: env.log.clone(),
            changes: changes_of_both(
                services.state.services.changed(),
                machines_part.state.services.changed(),
            ),
        }));
    machines_part
        .state
        .set_service_calls(Arc::new(ServicesForMachines(
            services.state.services.clone(),
        )));
    let pulls = hub_pulls::assemble(
        &env,
        hub_pulls::Deps {
            calls: Arc::new(ServicesForPulls(services.state.services.clone())),
        },
        config.hooks.pulls.clone(),
    )
    .await
    .map_err(io::Error::other)?;
    let transfers_part = hub_transfers::assemble(
        &env,
        hub_transfers::Deps {
            files: files.state.clone(),
            machines: (*machines).clone(),
            datalinks: machines_part.state.datalinks.clone(),
            push: machines_part.state.push.clone(),
        },
        config.hooks.transfers.clone(),
    )
    .await
    .map_err(io::Error::other)?;
    let terminals = hub_terminals::assemble(
        &env,
        hub_terminals::Deps {
            pty: config.pty.clone(),
            folders: sessions.folders().clone(),
        },
        config.hooks.terminals.clone(),
    )
    .await
    .map_err(io::Error::other)?;
    let state = Arc::new(AppState {
        agents: agents.state,
        sessions: sessions.clone(),
        machines_part: machines_part.state.clone(),
        web,
        config,
        env,
        rules: path_rules().clone(),
        transfers: transfers_part.state,
        sign_ins: sessions_part.state.sign_ins.clone(),
        plugins: plugins.state,
    });
    agent_parts.connect(&state);
    sessions.folders().forget_unused().await;
    #[cfg(feature = "test-hooks")]
    let transfers = state.transfers.downgrade();
    let parts = files
        .router
        .merge(agents.router)
        .merge(machines_part.router)
        .merge(sessions_part.router)
        .merge(folders.router)
        .merge(plugins.router)
        .merge(services.router)
        .merge(pulls.router)
        .merge(teams.router)
        .merge(schedules.router)
        .merge(terminals.router)
        .merge(transfers_part.router);
    let app = router(state.clone(), parts);
    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = stopped.await;
            })
            .await
    });
    state.machines_part.connect();
    state.transfers.start_up().await;
    state.machines_part.follow();
    sessions.bring_back();
    schedules.state.start();
    Ok(RunningServer {
        addr,
        web_found,
        stop: Some(stop),
        stop_requested,
        closing,
        #[cfg(feature = "test-hooks")]
        files: files.state,
        sessions,
        teams: teams.state,
        terminals: terminals.state.terminals,
        agent_mcp: sessions_part.state.agent_mcp,
        machines: machines_part.state,
        #[cfg(feature = "test-hooks")]
        transfers,
        stop_transfers: Mutex::new(transfers_part.stop),
        stop_machines: Mutex::new(machines_part.stop),
        stop_sessions: Mutex::new(sessions_part.stop),
        stop_folders: Mutex::new(folders.stop),
        stop_plugins: Mutex::new(plugins.stop),
        stop_services: Mutex::new(services.stop),
        stop_pulls: Mutex::new(pulls.stop),
        stop_teams: Mutex::new(teams.stop),
        stop_schedules: Mutex::new(schedules.stop),
        stop_terminals: Mutex::new(terminals.stop),
        task,
    })
}

#[cfg(test)]
mod tests;
