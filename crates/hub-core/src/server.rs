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
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use axum::Router;
#[cfg(feature = "test-hooks")]
use axum::body::Body;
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
use hub_machines::relays::Relays;
use hub_machines::update_api::{self, Updates};
use rusqlite::Connection;
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;

use crate::adapters::{
    AgentParts, MachineFiles, PluginSessions, PluginsOfLaunch, SessionMails, notices_for_push,
};
use crate::agent_mcp::AgentMcp;
use crate::agents;
use crate::auth::{self, AuthState};
use crate::clock::Clock;
use crate::config::{CoreConfig, ProxyOrigin};
use crate::error::ApiError;
use crate::files::{self, FilesState};
use crate::lock;
use crate::log::Log;
use crate::machines::datalink::DataLinks;
use crate::machines::probes::Probes;
use crate::machines::relay::Relay;
use crate::machines::{self, Machines};
use crate::messages::{ListSessions, Messages, SendMessage};
use crate::passkey::{self, Challenges};
#[cfg(feature = "test-hooks")]
pub use crate::plugins::service::PluginDrivers;
use crate::plugins::{self, PluginsState};
use crate::push::{self, Push};
use crate::rules::path_rules;
use crate::self_update::{SelfUpdate, Updater};
use crate::sessions::Sessions;
use crate::sign_ins::SignIns;
use crate::transfers::TransferId;
use crate::transfers::queue::{Publish, Transfers};
use crate::transfers::run::Runner;
use crate::transfers::run::sides::TransferSides;
use crate::transfers::wait::{MachineProbe, Waiter};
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

/// Switches for tests, set by `serve` from `HUB_TEST_*` variables. Without the `test-hooks`
/// feature this is empty and changes nothing.
#[derive(Debug, Clone, Default)]
pub struct TestHooks {
    /// `HUB_TEST_HANG`: every `/api/*` request is accepted and never answered, like a core that
    /// is stuck.
    #[cfg(feature = "test-hooks")]
    pub hang: bool,
    /// The version `GET /api/hub` reports instead of the package version (the executable's
    /// `.test-version` file, read by `serve`).
    #[cfg(feature = "test-hooks")]
    pub version: Option<String>,
    /// `HUB_TEST_SESSION_SCRIPT`: every agent's sessions are read through a
    /// `hub_agent::session::script::ScriptDriver` on this file, which it reads again on every
    /// driver call.
    #[cfg(feature = "test-hooks")]
    pub session_script: Option<PathBuf>,
    /// How far an event socket may fall behind before it is closed; `None` is the default of
    /// `Sessions` (DESIGN-05 K127). Only for tests that run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub events_capacity: Option<usize>,
    /// `HUB_TEST_EVENTS_PING_MS`: how often an event socket is pinged and its sign-in checked
    /// again; `None` is every 20 seconds.
    #[cfg(feature = "test-hooks")]
    pub events_ping: Option<Duration>,
    /// `HUB_TEST_GIT`: the git to run instead of the one on PATH; an empty path is as if there
    /// were none. Not checked for `.cmd` or `.bat`.
    #[cfg(feature = "test-hooks")]
    pub git: Option<PathBuf>,
    /// How often the working folders are looked at; `None` is every 2 seconds. Only for tests
    /// that run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub folders_poll: Option<Duration>,
    /// How often expired file watch leases are swept; `None` is every 5 seconds. Only for tests
    /// that run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub watch_sweep: Option<Duration>,
    /// How long an upload may go without a byte before it counts as stopped; `None` is 60
    /// seconds. Only for tests that run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub upload_idle: Option<Duration>,
    /// `HUB_TEST_UPLOAD_THROTTLE`: an upload is written no faster than this many bytes a
    /// second, so a progress bar can be seen moving; `None` is as fast as it comes.
    #[cfg(feature = "test-hooks")]
    pub upload_throttle: Option<u64>,
    /// How long a copy or move job waits before each item that is not a folder, so a test can
    /// watch it run (`HUB_TEST_JOB_ITEM_DELAY_MS`); `None` waits not at all.
    #[cfg(feature = "test-hooks")]
    pub job_item_delay: Option<Duration>,
    /// How long a transfer waits before each file or link, so a test can stop it on the way
    /// (`HUB_TEST_TRANSFER_ITEM_DELAY_MS`); `None` waits not at all.
    #[cfg(feature = "test-hooks")]
    pub transfer_item_delay: Option<Duration>,
    /// How long an agent idles before its quota is read again; `None` is 15 minutes. Only for
    /// tests that run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub quota_idle: Option<Duration>,
    /// `HUB_TEST_QUOTA_SCRIPT`: every agent's quota is read from this file instead of from its
    /// agent, read again on every read.
    #[cfg(feature = "test-hooks")]
    pub quota_script: Option<PathBuf>,
    /// Where the quota service notes the start of every read (agent, trigger, moment); `None`
    /// notes nothing. Only for tests that run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub quota_starts: Option<ReadStarts>,
    /// How long a sign-in to an agent's account may take; `None` is 15 minutes. Only for tests
    /// that run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub sign_in_limit: Option<Duration>,
    /// How long the result of such a sign-in is kept; `None` is 10 minutes. Only for tests that
    /// run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub sign_in_keep: Option<Duration>,
    /// How long a job of the plugins may take; `None` is 5 minutes. Only for tests that run the
    /// core in-process.
    #[cfg(feature = "test-hooks")]
    pub plugin_job_limit: Option<Duration>,
    /// How long an update may take in each agent; `None` is 4 minutes. Only for tests that run
    /// the core in-process.
    #[cfg(feature = "test-hooks")]
    pub plugin_settle_limit: Option<Duration>,
    /// How often the agents are looked at for plugins that are not as they are set; `None` is
    /// every minute. Only for tests that run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub plugin_sync: Option<Duration>,
    /// How long a failed job is kept; `None` is 10 minutes. Only for tests that run the core
    /// in-process.
    #[cfg(feature = "test-hooks")]
    pub plugin_job_keep: Option<Duration>,
    /// Manages the plugins of every kind of agent instead of the kind's own driver. Only for
    /// tests that run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub plugin_drivers: Option<PluginDrivers>,
    /// `HUB_TEST_PICTURE_SAVE_FAIL=1`: `render_html` fails every time it saves a copy.
    #[cfg(feature = "test-hooks")]
    pub picture_save_fail: bool,
    /// `HUB_TEST_LOCK_IDLE_SECS`: how many seconds a browser may go unused before it locks;
    /// `None` is 5 minutes.
    #[cfg(feature = "test-hooks")]
    pub lock_idle_secs: Option<i64>,
    /// Every ssh run reads this config file instead of the user's `~/.ssh/config`. Only for
    /// tests that run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub ssh_config: Option<PathBuf>,
    /// The `ssh` and `ssh-keygen` the machines run instead of the ones found on this machine
    /// (a test's `ssh` that stops answering, as a machine gone quiet does). Only for tests that
    /// run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub ssh_programs: Option<(PathBuf, PathBuf)>,
    /// How long a remote core may take to answer through a new forward; `None` is 30 seconds.
    /// Only for tests that run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub remote_start_wait: Option<Duration>,
    /// `HUB_TEST_INSTALL_BASE`: where a machine being added downloads the install script from,
    /// instead of the GitHub Pages site (`<base>/install.sh`, `<base>/install.ps1`).
    #[cfg(feature = "test-hooks")]
    pub install_base: Option<String>,
    /// The `hubId` the `hub` step of adding a machine reads instead of the remote's (a hub
    /// installed by the test itself has an id the test cannot know beforehand). Only for tests
    /// that run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub add_hub_id: Option<String>,
    /// The `hub` step of adding a machine waits for a permit of this once it has read the
    /// `hubId`, so a test can cancel it there. Only for tests that run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub add_hold: Option<Arc<tokio::sync::Semaphore>>,
    /// How long the browser the last relay held is kept after its socket ends; `None` is 5
    /// seconds. Only for tests that run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub relay_grace: Option<Duration>,
    /// How long a relay may answer no ping before its socket is closed; `None` is 30 seconds.
    /// Only for tests that run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub relay_pong_timeout: Option<Duration>,
    /// How long the Hub a message is for may take; `None` is 60 seconds. Only for tests that run
    /// the core in-process.
    #[cfg(feature = "test-hooks")]
    pub mail_wait: Option<Duration>,
    /// How long an agent waits for the Hub that owns its session to do what it called a tool for;
    /// `None` is 75 seconds. Only for tests that run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub request_wait: Option<Duration>,
    /// The update batch a core carries on after its restart waits for a permit of this once the
    /// result of its own update has been taken over, so a test can connect the machines first.
    /// Only for tests that run the core in-process.
    #[cfg(feature = "test-hooks")]
    pub carry_on_hold: Option<Arc<tokio::sync::Notify>>,
}

impl TestHooks {
    /// Those of what is in hub-base.
    pub fn base(&self) -> BaseHooks {
        #[cfg(feature = "test-hooks")]
        return BaseHooks {
            lock_idle_secs: self.lock_idle_secs,
            upload_idle: self.upload_idle,
            events_capacity: self.events_capacity,
            events_ping: self.events_ping,
            hang: self.hang,
            version: self.version.clone(),
        };
        // Not `BaseHooks {}`: hub-base's `testing` gives it its fields without this crate's feature.
        #[cfg(not(feature = "test-hooks"))]
        BaseHooks::default()
    }

    /// Those of the files.
    fn files(&self) -> files::Hooks {
        #[cfg(feature = "test-hooks")]
        return files::Hooks {
            watch_sweep: self.watch_sweep,
            upload_throttle: self.upload_throttle,
            job_item_delay: self.job_item_delay,
        };
        // Not `Hooks {}`, as for `base`.
        #[cfg(not(feature = "test-hooks"))]
        files::Hooks::default()
    }

    /// Those of the plugins.
    fn plugins(&self) -> plugins::Hooks {
        #[cfg(feature = "test-hooks")]
        return plugins::Hooks {
            job_limit: self.plugin_job_limit,
            settle_limit: self.plugin_settle_limit,
            sync: self.plugin_sync,
            job_keep: self.plugin_job_keep,
            drivers: self.plugin_drivers.clone(),
            git: self.git.clone(),
        };
        // Not `Hooks {}`, as for `base`.
        #[cfg(not(feature = "test-hooks"))]
        plugins::Hooks::default()
    }

    /// Those of the machines.
    fn machines(&self) -> hub_machines::Hooks {
        #[cfg(feature = "test-hooks")]
        return hub_machines::Hooks {
            ssh_config: self.ssh_config.clone(),
            ssh_programs: self.ssh_programs.clone(),
            remote_start_wait: self.remote_start_wait,
            install_base: self.install_base.clone(),
            add_hub_id: self.add_hub_id.clone(),
            add_hold: self.add_hold.clone(),
            relay_grace: self.relay_grace,
            relay_pong_timeout: self.relay_pong_timeout,
            mail_wait: self.mail_wait,
            request_wait: self.request_wait,
            carry_on_hold: self.carry_on_hold.clone(),
        };
        // Not `Hooks {}`, as for `base`.
        #[cfg(not(feature = "test-hooks"))]
        hub_machines::Hooks::default()
    }

    /// Those of the sessions.
    fn sessions(&self) -> hub_sessions::Hooks {
        #[cfg(feature = "test-hooks")]
        return hub_sessions::Hooks {
            session_script: self.session_script.clone(),
            git: self.git.clone(),
            folders_poll: self.folders_poll,
            quota_idle: self.quota_idle,
            quota_script: self.quota_script.clone(),
            quota_starts: self.quota_starts.clone(),
            sign_in_limit: self.sign_in_limit,
            sign_in_keep: self.sign_in_keep,
            picture_save_fail: self.picture_save_fail,
        };
        // Not `Hooks {}`, as for `base`.
        #[cfg(not(feature = "test-hooks"))]
        hub_sessions::Hooks::default()
    }

    fn hang(&self) -> bool {
        #[cfg(feature = "test-hooks")]
        return self.hang;
        #[cfg(not(feature = "test-hooks"))]
        false
    }

    /// The broadcast capacity of the event bus, when a test set one.
    fn events_capacity(&self) -> Option<usize> {
        #[cfg(feature = "test-hooks")]
        return self.events_capacity;
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    /// How long an agent idles before its quota is read again.
    #[cfg(test)]
    pub(crate) fn quota_idle(&self) -> Duration {
        self.sessions().quota_idle()
    }

    /// The version this core reports.
    pub(crate) fn version(&self) -> &str {
        #[cfg(feature = "test-hooks")]
        if let Some(v) = &self.version {
            return v;
        }
        env!("CARGO_PKG_VERSION")
    }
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
    pub(crate) transfers: Transfers,
    /// What the file routes keep (PRD-37).
    pub(crate) files: FilesState,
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
        .merge(crate::transfers::api::routes())
        .with_state(state.clone())
        .merge(parts)
        .merge(auth::routes(state.env.auth.clone()))
        .merge(lock::routes(state.env.auth.clone()));
    let auth = state.env.auth.clone();
    let hang = state.config.hooks.hang();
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
    /// `AppState::files`, for tests.
    #[cfg(feature = "test-hooks")]
    files: FilesState,
    sessions: Arc<Sessions>,
    agent_mcp: Arc<AgentMcp>,
    machines: MachinesState,
    /// The state, for the tests of the transfer engine.
    #[cfg(feature = "test-hooks")]
    transfers: Weak<AppState>,
    /// The queue of transfers, whose engines stop with the server.
    queue: Transfers,
    /// `Part::stop` of the sessions and of the plugins; the mutex only makes each `Sync`, as the
    /// tests share the server.
    stop_sessions: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    stop_plugins: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    task: JoinHandle<io::Result<()>>,
}

#[cfg(feature = "test-hooks")]
async fn read_for_test(resp: Response, port: u16) -> Result<(u16, Vec<u8>, u16), String> {
    let status = resp.status().as_u16();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .map_err(|e| e.to_string())?;
    Ok((status, body.to_vec(), port))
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

    /// The agents' MCP endpoint, so tests can get a key for it.
    pub fn agent_mcp(&self) -> Arc<AgentMcp> {
        self.agent_mcp.clone()
    }

    /// The remote machines, so tests can connect and disconnect them.
    pub fn machines(&self) -> Arc<Machines> {
        self.machines.machines.clone()
    }

    pub fn relay(&self) -> Relay {
        self.machines.relay.clone()
    }

    /// `method` `path` to machine `id` with the file transfers' client
    /// (`DataLinks::client`, `TransferClient::send`): the status, the body and the local port
    /// the request went to. `Err` is the `Debug` text of the `LinkError` or `TransferError`.
    #[cfg(feature = "test-hooks")]
    pub async fn data_request_for_test(
        &self,
        id: &str,
        method: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<(u16, Vec<u8>, u16), String> {
        let client = self
            .machines
            .datalinks
            .client(&id.to_string())
            .await
            .map_err(|e| format!("{e:?}"))?;
        let method = Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
        let resp = client
            .send(method, path, body.as_ref())
            .await
            .map_err(|e| format!("{e:?}"))?;
        read_for_test(resp, client.local_port()).await
    }

    /// [`RunningServer::data_request_for_test`] with `body` streamed
    /// (`TransferClient::send_stream`).
    #[cfg(feature = "test-hooks")]
    pub async fn data_stream_for_test(
        &self,
        id: &str,
        method: &str,
        path: &str,
        body: Vec<u8>,
    ) -> Result<(u16, Vec<u8>, u16), String> {
        let client = self
            .machines
            .datalinks
            .client(&id.to_string())
            .await
            .map_err(|e| format!("{e:?}"))?;
        let method = Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
        let len = body.len() as u64;
        let resp = client
            .send_stream(method, path, len, Body::from(body))
            .await
            .map_err(|e| format!("{e:?}"))?;
        read_for_test(resp, client.local_port()).await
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
        let Some(state) = self.transfers.upgrade() else {
            return "the core stopped".to_string();
        };
        crate::transfers::testing::run(&state, op, from, paths, to, dest, no_trash).await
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
        let Some(state) = self.transfers.upgrade() else {
            return "the core stopped".to_string();
        };
        crate::transfers::testing::write(&state, m, id, dest, offset, len, body).await
    }

    /// The transfers wait through `waiter` from now on, one with fake machines.
    // For the tests of PRD39-S6.
    #[cfg(feature = "test-hooks")]
    #[allow(dead_code)]
    pub(crate) fn replace_waiter_for_test(&self, waiter: Waiter) {
        if let Some(state) = self.transfers.upgrade() {
            state.transfers.replace_waiter_for_test(waiter);
        }
    }

    /// Tells why transfer `id` waits, as an hour of waiting would (PRD39-S5).
    #[cfg(feature = "test-hooks")]
    pub async fn notify_stuck_for_test(&self, id: &str) {
        self.queue.notify_stuck(&id.to_string()).await;
    }

    /// Stops accepting, closes the event sockets and the machines' forwards, ends the sign-ins and the
    /// job of the plugins, lets open requests finish and the sockets close (up to a few seconds)
    /// and returns. The live sessions are not ended here: see [`Sessions::shutdown`].
    pub async fn stop(mut self) -> io::Result<()> {
        // First: an engine must write nothing once another core may run on the same data.
        self.queue.stop_all();
        self.closing.send_replace(true);
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        self.machines.shutdown_links().await;
        // The caller may drop the runtime next, which would cut a socket off before its close
        // frame went out.
        let mut sockets = self.machines.sockets.subscribe();
        let sockets_closed = tokio::time::timeout(STOP_GRACE, async move {
            // Err: every socket and the server are gone already.
            let _ = sockets.wait_for(|open| *open == 0).await;
        });
        let stop_sessions = self.stop_sessions.into_inner();
        let stop_sessions = stop_sessions.unwrap_or_else(|p| p.into_inner());
        let stop_plugins = self.stop_plugins.into_inner();
        let stop_plugins = stop_plugins.unwrap_or_else(|p| p.into_inner());
        let (served, _, (), ()) = tokio::join!(
            tokio::time::timeout(STOP_GRACE, &mut self.task),
            sockets_closed,
            // Waited for, as the caller may drop the runtime next: their CLIs must be gone by
            // then.
            stop_sessions(),
            stop_plugins()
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
    if let Some(capacity) = config.hooks.events_capacity() {
        bus.set_capacity(capacity);
    }
    let auth = AuthState::new(
        addr.port(),
        config.core(),
        db.clone(),
        log.clone(),
        config.hooks.base(),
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
        hooks: config.hooks.base(),
    };
    let machines_hooks = config.hooks.machines();
    let (browsers_tx, browsers) = watch::channel(0);
    let relays = Relays::new(browsers_tx.clone(), machines_hooks.relay_grace());
    let messages = Arc::new(Messages::new(
        config.computer_name.clone(),
        log.clone(),
        relays.clone(),
        machines_hooks.mail_wait(),
        machines_hooks.request_wait(),
    ));
    let push = Arc::new(Push::new(db.clone(), log.clone(), config.clock.clone()));
    let (notices_tx, notices) = tokio::sync::mpsc::unbounded_channel();
    let kinds = Kinds::new(hub_agent::adapters::ALL);
    let remote = Arc::new(MachineFiles::default());
    let files = files::assemble(
        &env,
        files::Deps {
            remote: remote.clone(),
        },
        config.hooks.files(),
    )
    .await
    .map_err(io::Error::other)?;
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
        config.hooks.sessions(),
    )
    .await
    .map_err(io::Error::other)?;
    let sessions = sessions_part.state.sessions.clone();
    messages.set_inbox(Arc::new(SessionMails(Arc::downgrade(&sessions))));
    let machines = {
        let rows = machines::load(&db).await.map_err(io::Error::other)?;
        let ssh = machines_hooks.ssh(config.data_dir.clone(), config.askpass_exe.clone());
        // Weak: the bus must not outlive the server for this.
        let bus = Arc::downgrade(&bus);
        let http = machines::http_client();
        Arc::new(Machines::new(
            rows,
            machines::Setup {
                remote: Arc::new(machines::SshRemote {
                    ssh: ssh.clone(),
                    http: http.clone(),
                }),
                ssh,
                http,
                db: db.clone(),
                log: log.clone(),
                publish: Arc::new(move |kind: &str, data: serde_json::Value| {
                    if let Some(bus) = bus.upgrade() {
                        bus.publish(kind, None, data);
                    }
                }),
                start_wait: machines_hooks.remote_start_wait(),
                data_links: true,
                releases: Some(config.updater.clone()),
            },
        ))
    };
    remote.connect(machines.clone());
    messages.set_machines((*machines).clone());
    // The relays give the notifier the notices of this Hub's sessions on the remote machines
    // (DESIGN-34 I3).
    let (remote_tx, remote) = tokio::sync::mpsc::unbounded_channel();
    let (notes, notices) = notices_for_push(&sessions, notices);
    push::notifier::spawn(
        &notes,
        push.clone(),
        notices,
        push::notifier::Inputs {
            remote,
            machines: (*machines).clone(),
            bus: Arc::downgrade(&bus),
        },
    );
    // Before the machines connect: it follows their states from the bus.
    let relay = Relay::start(
        (*machines).clone(),
        Arc::downgrade(&bus),
        remote_tx,
        messages.clone(),
        browsers_tx.subscribe(),
        config
            .hooks
            .events_capacity()
            .unwrap_or(crate::sessions::BUS_CAPACITY),
    );
    let (sockets_tx, _) = watch::channel(0);
    let probes = Probes::new(config.clock.clone());
    let self_update = SelfUpdate::new(config.updater.clone());
    let plan = update_api::read_plan(&config.data_dir, &log);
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
    let datalinks = DataLinks::new((*machines).clone(), config.hooks.version().to_string());
    let machines_part = MachinesState {
        config: env.config.clone(),
        db: db.clone(),
        log: log.clone(),
        clock: env.clock.clone(),
        auth: auth.clone(),
        bus: bus.clone(),
        closing: closing_rx.clone(),
        stop_requested: stop_tx.clone(),
        rules: path_rules().clone(),
        hooks: machines_hooks,
        base_hooks: env.hooks.clone(),
        received: Arc::default(),
        messages,
        sockets: sockets_tx,
        browsers: browsers_tx,
        relays,
        push,
        machines: machines.clone(),
        datalinks: datalinks.clone(),
        relay: relay.clone(),
        probes: Arc::new(probes),
        add_jobs: Arc::default(),
        self_update: Arc::new(self_update),
        updates: Arc::new(Updates::new(plan.clone())),
        plan,
    };
    let machines_routes = hub_machines::routes().with_state(machines_part.clone());
    let plugins = plugins::assemble(
        &env,
        plugins::Deps {
            kinds: kinds.clone(),
            agent_env: config.agent_env(),
            folders: sessions.folders().clone(),
            places: Arc::new(PluginSessions(sessions.clone())),
        },
        config.hooks.plugins(),
    )
    .await
    .map_err(io::Error::other)?;
    sessions.set_launch_plugins(Arc::new(PluginsOfLaunch(
        plugins.state.project_plugins.clone(),
    )));
    // The engine reaches this machine through the state it is part of, so it is made with it.
    let state = Arc::new_cyclic(|weak: &Weak<AppState>| {
        let probe = Arc::new(MachineProbe {
            datalinks: datalinks.clone(),
            machines: (*machines).clone(),
        });
        // Called while a transfer waits, so it only hands the change to the queue.
        let state = weak.clone();
        let on_change = Arc::new(move |t: &TransferId| {
            if let Some(state) = state.upgrade() {
                state.transfers.changed(t);
            }
        });
        let state = weak.clone();
        let on_stuck = Arc::new(move |t: &TransferId| {
            if let Some(state) = state.upgrade() {
                state.transfers.stuck(t);
            }
        });
        let waiter = Waiter::new(db.clone(), probe, on_change, on_stuck);
        let sides = Arc::new(TransferSides::new(weak.clone(), waiter));
        let runner = Runner::new(db.clone(), sides.clone(), config.clock.clone());
        #[cfg(feature = "test-hooks")]
        let runner = runner.with_item_delay(config.hooks.transfer_item_delay);
        // Weak, as for the machines: the bus must not outlive the server for this.
        let bus = Arc::downgrade(&sessions);
        let publish: Publish = Arc::new(move |kind: &str, data: serde_json::Value| {
            if let Some(sessions) = bus.upgrade() {
                sessions.publish(kind, None, data);
            }
        });
        let transfers = Transfers::new(
            db.clone(),
            sides,
            runner,
            config.clock.clone(),
            log.clone(),
            publish,
        );
        AppState {
            port: addr.port(),
            log,
            db,
            sessions: sessions.clone(),
            machines_part,
            web,
            config,
            auth,
            env,
            rules: path_rules().clone(),
            passkey_challenges: Challenges::default(),
            transfers,
            files: files.state.clone(),
            sign_ins: sessions_part.state.sign_ins.clone(),
            plugins: plugins.state,
        }
    });
    agent_parts.connect(&state);
    #[cfg(feature = "test-hooks")]
    let transfers = Arc::downgrade(&state);
    let parts = files
        .router
        .merge(agents.router)
        .merge(machines_routes)
        .merge(sessions_part.router)
        .merge(plugins.router);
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
    // Taken before `start_up`: a transfer it carries on with may end before a task would get
    // to subscribe.
    crate::transfers::push::spawn_transfers(
        state.machines_part.push.clone(),
        state.transfers.notices(),
        (*state.machines_part.machines).clone(),
        state.env.closing.clone(),
    );
    // After the machines start connecting: a transfer waits for one that is not there yet.
    state.transfers.start_up().await;
    state.transfers.start_cleanup();
    let queue = state.transfers.clone();
    state.machines_part.follow();
    Ok(RunningServer {
        queue,
        addr,
        web_found,
        stop: Some(stop),
        stop_requested,
        closing,
        #[cfg(feature = "test-hooks")]
        files: files.state,
        sessions,
        agent_mcp: sessions_part.state.agent_mcp,
        machines: state.machines_part.clone(),
        #[cfg(feature = "test-hooks")]
        transfers,
        stop_sessions: Mutex::new(sessions_part.stop),
        stop_plugins: Mutex::new(plugins.stop),
        task,
    })
}
