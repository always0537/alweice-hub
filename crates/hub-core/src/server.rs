//! The HTTP server: the routes, behind the request checks of `hub_base::web`.
//! `/mcp`, the agents' MCP endpoint, is outside `/api`: it gets no Origin, Content-Type or
//! sign-in check (only Host, method and the body limit) and checks the key of the request itself
//! (see `agent_mcp`).
//!
//! Serving also connects every remote machine once (see `machines`); stopping ends their
//! forwards.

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
pub use hub_base::web::CSP;
use hub_base::web::layers;
use hub_base::{BaseHooks, PartEnv};
use hub_machines::MachinesState;
use hub_platform::pty::PtyHost;
use hub_terminals::Terminals;
use rusqlite::Connection;
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;

use crate::adapters::{
    AgentParts, MachineFiles, PluginSessions, PluginsOfLaunch, ServicesForMachines, SessionMails,
    ToolsOfServices, changes_of_both, notices_for_push,
};
use crate::agent_mcp::AgentMcp;
use crate::agents;
use crate::auth::{self, AuthState};
use crate::clock::Clock;
use crate::config::{CoreConfig, ProxyOrigin};
use crate::error::ApiError;
use crate::files;
#[cfg(feature = "test-hooks")]
use crate::files::FilesState;
use crate::lock;
use crate::log::Log;
use crate::machines::Machines;
use crate::machines::relay::Relay;
use crate::messages::{ListSessions, SendMessage};
use crate::passkey::{self, Challenges};
#[cfg(feature = "test-hooks")]
pub use crate::plugins::service::PluginDrivers;
use crate::plugins::{self, PluginsState};
use crate::rules::path_rules;
use crate::self_update::Updater;
use crate::sessions::Sessions;
use crate::sign_ins::SignIns;
use crate::transfers::TransfersState;
#[cfg(feature = "test-hooks")]
use crate::transfers::wait::Waiter;
use crate::web::WebFiles;
#[cfg(feature = "test-hooks")]
pub use hub_sessions::quotas::{ReadStart, ReadStarts};

/// How long a stop waits for open requests before dropping them; well under the ~5 s Windows
/// allows after the console window is closed.
const STOP_GRACE: Duration = Duration::from_secs(2);

pub struct ServerConfig {
    pub data_dir: PathBuf,
    pub web_dir: PathBuf,
    /// This run's CLI token (the content of the `token` file).
    pub token: String,
    pub clock: Arc<dyn Clock>,
    /// The home folder agents' folders are under; `None` when it cannot be found (the agent
    /// routes then answer 500, everything else works).
    pub home: Option<PathBuf>,
    /// Replaces PATH when looking for agent CLIs (`HUB_TEST_PATH` with the `test-hooks`
    /// feature); `None` uses the real PATH.
    pub search_path: Option<OsString>,
    pub hooks: TestHooks,
    /// The `proxy-origins` setting, read from config.json at start; it does not change while
    /// the core runs. The Host and Origin checks accept these as well (see `guard`).
    pub proxy_origins: Vec<ProxyOrigin>,
    /// The `alweice-hub` executable, which ssh runs as its askpass program when a password is
    /// given (adding a machine). Not checked: nothing else needs it.
    pub askpass_exe: PathBuf,
    /// How the core updates its own install; the executable hands it in.
    pub updater: Arc<dyn Updater>,
    pub pty: Arc<dyn PtyHost>,
    /// What this computer is called to an agent on another one.
    pub computer_name: String,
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

    /// Where agents are looked at: the home folder, and PATH from `search_path` or the
    /// environment. `None` when the home folder is unknown.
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

/// Switches for tests, set by `serve` from `HUB_TEST_*` variables or by the tests themselves.
/// Without the `test-hooks` feature each part's are empty and change nothing.
#[derive(Debug, Clone, Default)]
pub struct TestHooks {
    pub base: BaseHooks,
    pub files: hub_files::Hooks,
    pub plugins: hub_plugins::Hooks,
    pub services: hub_services::Hooks,
    pub sessions: hub_sessions::Hooks,
    pub machines: hub_machines::Hooks,
    pub terminals: hub_terminals::Hooks,
    pub transfers: hub_transfers::Hooks,
}

pub struct AppState {
    pub(crate) port: u16,
    pub(crate) config: ServerConfig,
    pub(crate) db: Db,
    pub(crate) web: WebFiles,
    pub(crate) log: Log,
    pub(crate) auth: AuthState,
    /// What the parts of the core are made with.
    pub(crate) env: PartEnv,
    /// The rules of every part's paths.
    pub(crate) rules: PathRules,
    /// The session list.
    pub(crate) sessions: Arc<Sessions>,
    /// The passkey challenge of each browser sign-in (PRD-27); empty at start.
    pub(crate) passkey_challenges: Challenges,
    /// The remote machines and what talks to them.
    pub(crate) machines_part: MachinesState,
    /// The queue of file transfers between machines (PRD-39 C3b), with the engine that runs
    /// them and both ends of each.
    pub(crate) transfers: TransfersState,
    /// The sign-ins to the agents' accounts (PRD-45).
    pub(crate) sign_ins: SignIns,
    /// The plugin marketplaces, the installed plugins and the jobs that change them (PRD-53).
    pub(crate) plugins: PluginsState,
}

impl AppState {
    /// Logs what went wrong and returns the 500 to send. `context` and `err` must not hold
    /// secrets.
    pub(crate) fn internal(&self, context: &str, err: impl std::fmt::Display) -> ApiError {
        crate::error::internal(&self.log, context, err)
    }

    pub fn config(&self) -> &ServerConfig {
        &self.config
    }
}

/// Any path outside `/api`: the web files.
async fn fallback(State(state): State<Arc<AppState>>, method: Method, uri: Uri) -> Response {
    state.web.respond(&method, uri.path()).await
}

/// The most bytes the body of a request to `path` may have.
#[cfg(test)]
pub(crate) fn body_limit_of(path: &str) -> usize {
    path_rules().limit_of_request(path)
}

/// `parts`: the routes of the parts, with their state.
pub(crate) fn router(state: Arc<AppState>, parts: Router) -> Router {
    let routes = Router::new()
        .merge(passkey::routes())
        .with_state(state.clone())
        .merge(parts)
        .merge(auth::routes(state.env.auth.clone()))
        .merge(lock::routes(state.env.auth.clone()));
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
    stop_requested: watch::Receiver<bool>,
    /// Set by `stop`: closes the event sockets.
    closing: watch::Sender<bool>,
    /// What the file routes keep, for tests.
    #[cfg(feature = "test-hooks")]
    files: FilesState,
    sessions: Arc<Sessions>,
    terminals: Arc<Terminals>,
    agent_mcp: Arc<AgentMcp>,
    machines: MachinesState,
    /// The state, for the tests of the transfer engine.
    #[cfg(feature = "test-hooks")]
    transfers: Weak<crate::transfers::TransfersInner>,
    /// `Part::stop` of the transfers, of the machines, of the sessions, of the plugins, of the
    /// services and of the terminals; the mutex only makes each `Sync`, as the tests share the server.
    stop_transfers: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    stop_machines: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    stop_sessions: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    stop_plugins: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    stop_services: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    stop_terminals: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    task: JoinHandle<io::Result<()>>,
}

impl RunningServer {
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Whether the web folder had an `index.html` when serving started (requests check again
    /// each time).
    pub fn web_found(&self) -> bool {
        self.web_found
    }

    /// Completes once `POST /api/hub/stop` has been answered (or the server is gone).
    pub fn stop_requested(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut rx = self.stop_requested.clone();
        async move {
            let _ = rx.wait_for(|requested| *requested).await;
        }
    }

    /// The sessions the routes use, so they can be ended together with the server (K24).
    pub fn sessions(&self) -> Arc<Sessions> {
        self.sessions.clone()
    }

    pub fn terminals(&self) -> Arc<Terminals> {
        self.terminals.clone()
    }

    /// The agents' MCP endpoint, so tests can get a key for it.
    pub fn agent_mcp(&self) -> Arc<AgentMcp> {
        self.agent_mcp.clone()
    }

    /// The remote machines, so tests can connect and disconnect them.
    pub fn machines(&self) -> Arc<Machines> {
        self.machines.machines.clone()
    }

    pub fn relay(&self) -> Relay {
        self.machines.relay()
    }

    /// `DataLinks::request_for_test`.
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

    /// How many event sockets another Hub relays this core through now.
    #[cfg(feature = "test-hooks")]
    pub fn relays(&self) -> usize {
        self.machines.relays()
    }

    /// How many browsers count for the quota service now (`MachinesState::browsers`).
    #[cfg(feature = "test-hooks")]
    pub fn browsers(&self) -> usize {
        self.machines.browsers()
    }

    /// How many folders the system watches for the file watches now: folders on Linux,
    /// first-level folders or drive roots on Windows.
    #[cfg(feature = "test-hooks")]
    pub fn watched_dirs(&self) -> usize {
        self.files.watched_dirs()
    }

    /// How many file ids of transfers this core keeps a part's state for.
    #[cfg(feature = "test-hooks")]
    pub fn transfer_parts_kept(&self) -> usize {
        self.files.transfer_parts_kept()
    }

    /// Plans `paths` on machine `from` (one batch), writes the transfer to `dest` on `to` as
    /// PRD39-S4b would, without new names or conflicts (every answer `fail`), and runs it to its
    /// end: `done`, `partial`, `failed` or `cancelled`, or why it could not run.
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

    /// One write of a part (I5) on machine `m` (`local` too) through the transfer engine's
    /// side of it: `Ok(())` or the error, as their `Debug` text.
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

    /// The transfers wait through `waiter` from now on, one with fake machines.
    // For the tests of PRD39-S6.
    #[cfg(feature = "test-hooks")]
    #[allow(dead_code)]
    pub(crate) fn replace_waiter_for_test(&self, waiter: Waiter) {
        if let Some(state) = TransfersState::upgrade(&self.transfers) {
            state.replace_waiter_for_test(waiter);
        }
    }

    /// Tells why transfer `id` waits, as an hour of waiting would (PRD39-S5).
    #[cfg(feature = "test-hooks")]
    pub async fn notify_stuck_for_test(&self, id: &str) {
        if let Some(state) = TransfersState::upgrade(&self.transfers) {
            state.notify_stuck_for_test(id).await;
        }
    }

    /// Stops accepting, closes the event sockets and the machines' forwards, ends the sign-ins and the
    /// job of the plugins, lets open requests finish and the sockets close (up to a few seconds)
    /// and returns. The live sessions and the terminals are not ended here: see
    /// [`Sessions::shutdown`] and [`Terminals::shutdown`].
    pub async fn stop(mut self) -> io::Result<()> {
        // First: an engine must write nothing once another core may run on the same data.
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
        let stop_plugins = self.stop_plugins.into_inner();
        let stop_plugins = stop_plugins.unwrap_or_else(|p| p.into_inner());
        let stop_services = self.stop_services.into_inner();
        let stop_services = stop_services.unwrap_or_else(|p| p.into_inner());
        let stop_terminals = self.stop_terminals.into_inner();
        let stop_terminals = stop_terminals.unwrap_or_else(|p| p.into_inner());
        let (served, (), (), (), (), ()) = tokio::join!(
            tokio::time::timeout(STOP_GRACE, &mut self.task),
            // The caller may drop the runtime next, which would cut an event socket off before
            // its close frame went out.
            stop_machines(),
            // Waited for, as the caller may drop the runtime next: their CLIs must be gone by
            // then.
            stop_sessions(),
            stop_plugins(),
            // A sign-in cut off while it is renewed would be lost.
            stop_services(),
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

/// Serves on `listener` in a background task. `conn` is the opened, upgraded `hub.db`.
pub async fn serve(
    listener: TcpListener,
    conn: Connection,
    config: ServerConfig,
) -> io::Result<RunningServer> {
    let addr = listener.local_addr()?;
    let web = WebFiles::new(&config.web_dir);
    let web_found = web.found();
    let (stop_tx, stop_requested) = watch::channel(false);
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
    let sessions_part = hub_sessions::assemble(
        &env,
        hub_sessions::Deps {
            kinds: kinds.clone(),
            agent_env: config.agent_env(),
            files: files.state.clone(),
            tools: vec![
                Arc::new(ListSessions(messages.clone())),
                Arc::new(SendMessage(messages.clone())),
            ],
            browsers,
            // Needs you, done and failed go to the notifier, which pushes them (PRD-25).
            notices: Some(notices_tx),
        },
        config.hooks.sessions.clone(),
    )
    .await
    .map_err(io::Error::other)?;
    let sessions = sessions_part.state.sessions.clone();
    let inbox = SessionMails(Arc::downgrade(&sessions));
    machines_part.state.set_inbox(Arc::new(inbox));
    let (notes, notices) = notices_for_push(&sessions, notices);
    let (plugin_notices_tx, plugin_notices) = tokio::sync::mpsc::unbounded_channel();
    machines_part
        .state
        .set_notes(&notes, notices, plugin_notices);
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
        port: addr.port(),
        log,
        db,
        sessions: sessions.clone(),
        machines_part: machines_part.state.clone(),
        web,
        config,
        auth,
        env,
        rules: path_rules().clone(),
        passkey_challenges: Challenges::default(),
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
        .merge(plugins.router)
        .merge(services.router)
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
    // After the routes are up; no machine waits for another.
    state.machines_part.connect();
    // After the machines start connecting: a transfer waits for one that is not there yet.
    state.transfers.start_up().await;
    state.machines_part.follow();
    Ok(RunningServer {
        addr,
        web_found,
        stop: Some(stop),
        stop_requested,
        closing,
        #[cfg(feature = "test-hooks")]
        files: files.state,
        sessions,
        terminals: terminals.state.terminals,
        agent_mcp: sessions_part.state.agent_mcp,
        machines: machines_part.state,
        #[cfg(feature = "test-hooks")]
        transfers,
        stop_transfers: Mutex::new(transfers_part.stop),
        stop_machines: Mutex::new(machines_part.stop),
        stop_sessions: Mutex::new(sessions_part.stop),
        stop_plugins: Mutex::new(plugins.stop),
        stop_services: Mutex::new(services.stop),
        stop_terminals: Mutex::new(terminals.stop),
        task,
    })
}
