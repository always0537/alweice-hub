//! The HTTP server: the request checks in order (Host → method → Origin → Content-Type → body
//! limit → sign-in → routes), the routes, and the response headers every answer carries.
//! `/mcp`, the agents' MCP endpoint, is outside `/api`: it gets no Origin, Content-Type or
//! sign-in check (only Host, method and the body limit) and checks the key of the request itself
//! (see `agent_mcp`).
//!
//! Serving also connects every remote machine once (see `machines`); stopping ends their
//! forwards.

use std::collections::HashSet;
use std::ffi::OsString;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{Next, from_fn_with_state, map_response};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::StreamExt;
use http_body_util::Limited;
use hub_agent::session::SessionDriver;
#[cfg(feature = "test-hooks")]
use hub_agent::session::script::ScriptDriver;
use hub_agent::{AgentEnv, Kinds};
use rusqlite::Connection;
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::agent_mcp::{self, AgentMcp, AgentTool};
use crate::agents;
use crate::attachments;
use crate::auth::{self, LoginLimiter};
use crate::clock::Clock;
use crate::config::ProxyOrigin;
use crate::devices;
use crate::dirs;
use crate::error::ApiError;
use crate::events;
use crate::files::{self, Files};
use crate::guard;
use crate::hub;
use crate::lock::{self, Locks};
use crate::log::Log;
use crate::machines::add::Jobs;
use crate::machines::datalink::DataLinks;
use crate::machines::probes::Probes;
use crate::machines::relay::Relay;
use crate::machines::{self, Machines};
use crate::messages::requests::REQUESTS_PATH;
use crate::messages::{ListSessions, Messages, Received, SendMessage};
use crate::passkey::{self, Challenges};
use crate::pictures::{self, RenderHtml};
#[cfg(feature = "test-hooks")]
pub use crate::plugins::service::PluginDrivers;
use crate::plugins::{self, projects::ProjectPlugins, service::Plugins};
use crate::push::{self, Push};
use crate::quotas::{self, QuotaSettings, ReadOverride};
#[cfg(feature = "test-hooks")]
pub use crate::quotas::{ReadStart, ReadStarts};
use crate::relays::Relays;
use crate::self_update::{SelfUpdate, Updater};
use crate::sessions::Sessions;
use crate::sessions_api;
use crate::sign_ins::{self, SignIns};
use crate::transfers::TransferId;
use crate::transfers::queue::{Publish, Transfers};
use crate::transfers::run::Runner;
use crate::transfers::run::sides::TransferSides;
use crate::transfers::wait::{MachineProbe, Waiter};
use crate::update_api::{self, Updates};
use crate::web::WebFiles;

/// The largest request body accepted, but for the paths `body_limit_of` gives more.
pub const BODY_LIMIT: usize = 64 * 1024;

/// The same where a message of an agent comes in, whose 64 KB may take six times as much in JSON,
/// and where an agent's whole prompt does.
pub(crate) const MESSAGE_BODY_LIMIT: usize = 1024 * 1024;

pub const CSP: &str =
    "default-src 'self'; img-src 'self' https: data: blob:; frame-ancestors 'none'";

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
    fn hang(&self) -> bool {
        #[cfg(feature = "test-hooks")]
        return self.hang;
        #[cfg(not(feature = "test-hooks"))]
        false
    }

    /// Whether `render_html` fails every time it saves a copy (`HUB_TEST_PICTURE_SAVE_FAIL`).
    pub(crate) fn picture_save_fail(&self) -> bool {
        #[cfg(feature = "test-hooks")]
        return self.picture_save_fail;
        #[cfg(not(feature = "test-hooks"))]
        false
    }

    /// The driver that replaces every adapter's session driver (`HUB_TEST_SESSION_SCRIPT`).
    fn session_driver(&self) -> Option<Arc<dyn SessionDriver>> {
        #[cfg(feature = "test-hooks")]
        if let Some(script) = &self.session_script {
            return Some(Arc::new(ScriptDriver::new(script.clone())));
        }
        None
    }

    /// The broadcast capacity of the event bus, when a test set one.
    fn events_capacity(&self) -> Option<usize> {
        #[cfg(feature = "test-hooks")]
        return self.events_capacity;
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    /// How often an event socket is pinged and its sign-in checked again.
    pub(crate) fn events_ping(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.events_ping {
            return every;
        }
        crate::events::PING_EVERY
    }

    /// How many seconds a browser may go unused before it locks.
    pub(crate) fn lock_after_secs(&self) -> i64 {
        #[cfg(feature = "test-hooks")]
        if let Some(secs) = self.lock_idle_secs {
            return secs;
        }
        crate::lock::LOCK_AFTER_SECS
    }

    /// The git the working folders are asked about with: `HUB_TEST_GIT` when set, else the one
    /// on the process's PATH (not `search_path`), unless it is a `.cmd` or `.bat`.
    fn git(&self) -> Option<PathBuf> {
        #[cfg(feature = "test-hooks")]
        if let Some(git) = &self.git {
            return (!git.as_os_str().is_empty()).then(|| git.clone());
        }
        crate::folders::probe::usable_git(hub_platform::find_executable(
            "git",
            std::env::var_os("PATH").as_deref(),
        ))
    }

    /// How often the working folders are looked at.
    fn folders_poll(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.folders_poll {
            return every;
        }
        crate::folders::POLL_EVERY
    }

    /// How often expired file watch leases are swept.
    fn watch_sweep(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.watch_sweep {
            return every;
        }
        files::watch::WATCH_SWEEP_EVERY
    }

    /// How long an upload may go without a byte before it counts as stopped.
    pub(crate) fn upload_idle(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(idle) = self.upload_idle {
            return idle;
        }
        files::upload::IDLE
    }

    /// How many bytes a second an upload is written at most; `None` is no limit.
    pub(crate) fn upload_throttle(&self) -> Option<u64> {
        #[cfg(feature = "test-hooks")]
        return self.upload_throttle;
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    /// How long an agent idles before its quota is read again.
    pub(crate) fn quota_idle(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(idle) = self.quota_idle {
            return idle;
        }
        quotas::IDLE_EVERY
    }

    /// How long a sign-in to an agent's account may take.
    fn sign_in_limit(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(limit) = self.sign_in_limit {
            return limit;
        }
        sign_ins::LIMIT
    }

    /// How long the result of a sign-in to an agent's account is kept.
    fn sign_in_keep(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(keep) = self.sign_in_keep {
            return keep;
        }
        sign_ins::KEEP
    }

    /// How long a job of the plugins may take.
    fn plugin_job_limit(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(limit) = self.plugin_job_limit {
            return limit;
        }
        plugins::service::LIMIT
    }

    /// How long an update of a plugin may take in each agent.
    fn plugin_settle_limit(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(limit) = self.plugin_settle_limit {
            return limit;
        }
        plugins::service::SETTLE_LIMIT
    }

    /// How often the agents are looked at for plugins that are not as they are set.
    fn plugin_sync(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(every) = self.plugin_sync {
            return every;
        }
        plugins::service::SYNC
    }

    /// How long a failed job of the plugins is kept.
    fn plugin_job_keep(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(keep) = self.plugin_job_keep {
            return keep;
        }
        plugins::service::KEEP
    }

    /// What manages the agents' plugins instead of each kind's own driver, when a test set it.
    fn plugin_drivers(&self) -> Option<plugins::service::PluginDrivers> {
        #[cfg(feature = "test-hooks")]
        return self.plugin_drivers.clone();
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    /// What every quota read goes through instead of the agent's reader
    /// (`HUB_TEST_QUOTA_SCRIPT`).
    fn quota_reader(&self) -> Option<ReadOverride> {
        #[cfg(feature = "test-hooks")]
        if let Some(script) = &self.quota_script {
            return Some(quotas::script::script_reader(script.clone()));
        }
        None
    }

    /// The SSH calls for the machines, with the test's ssh config when there is one.
    fn ssh(&self, data_dir: PathBuf, askpass_exe: PathBuf) -> hub_ssh::Ssh {
        #[allow(unused_mut)]
        let mut ssh = hub_ssh::Ssh::new(data_dir, askpass_exe);
        #[cfg(feature = "test-hooks")]
        if let Some((program, keygen)) = &self.ssh_programs {
            ssh = ssh.with_ssh_program(program.clone(), keygen.clone());
        }
        #[cfg(feature = "test-hooks")]
        if let Some(config) = &self.ssh_config {
            ssh = ssh.with_config_file(config.clone());
        }
        ssh
    }

    /// How long a remote core may take to answer through a new forward.
    fn remote_start_wait(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(wait) = self.remote_start_wait {
            return wait;
        }
        machines::START_WAIT
    }

    /// Where a machine being added downloads the install script from.
    pub(crate) fn install_base(&self) -> &str {
        #[cfg(feature = "test-hooks")]
        if let Some(base) = &self.install_base {
            return base;
        }
        machines::add::INSTALL_BASE
    }

    /// The `hubId` adding a machine reads instead of the remote's, when a test set one.
    pub(crate) fn add_hub_id(&self) -> Option<&str> {
        #[cfg(feature = "test-hooks")]
        return self.add_hub_id.as_deref();
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    /// What the `hub` step of adding a machine waits for, when a test set it.
    pub(crate) fn add_hold(&self) -> Option<Arc<tokio::sync::Semaphore>> {
        #[cfg(feature = "test-hooks")]
        return self.add_hold.clone();
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    /// How long the browser the last relay held is kept after its socket ends.
    fn relay_grace(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(grace) = self.relay_grace {
            return grace;
        }
        crate::events::RELAY_GRACE
    }

    fn mail_wait(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(wait) = self.mail_wait {
            return wait;
        }
        crate::messages::MAIL_WAIT
    }

    fn request_wait(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(wait) = self.request_wait {
            return wait;
        }
        crate::messages::requests::REQUEST_WAIT
    }

    /// What carrying on an update batch after a restart waits for, when a test set it.
    pub(crate) fn carry_on_hold(&self) -> Option<Arc<tokio::sync::Notify>> {
        #[cfg(feature = "test-hooks")]
        return self.carry_on_hold.clone();
        #[cfg(not(feature = "test-hooks"))]
        None
    }

    /// How long a relay may answer no ping before its socket is closed.
    pub(crate) fn relay_pong_timeout(&self) -> Duration {
        #[cfg(feature = "test-hooks")]
        if let Some(timeout) = self.relay_pong_timeout {
            return timeout;
        }
        crate::events::RELAY_PONG_TIMEOUT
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

/// The database connection, used from blocking tasks.
#[derive(Clone)]
pub(crate) struct Db(Arc<Mutex<Connection>>);

impl Db {
    pub(crate) fn new(conn: Connection) -> Db {
        Db(Arc::new(Mutex::new(conn)))
    }

    pub(crate) async fn call<T, F>(&self, f: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    {
        let db = self.clone();
        tokio::task::spawn_blocking(move || db.call_blocking(f))
            .await
            .map_err(|e| e.to_string())?
    }

    /// [`Db::call`] on a thread that may block.
    pub(crate) fn call_blocking<T>(
        &self,
        f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>,
    ) -> Result<T, String> {
        let mut conn = self.0.lock().unwrap_or_else(|p| p.into_inner());
        f(&mut conn).map_err(|e| e.to_string())
    }
}

pub struct AppState {
    pub(crate) port: u16,
    pub(crate) config: ServerConfig,
    pub(crate) kinds: Kinds,
    pub(crate) db: Db,
    pub(crate) web: WebFiles,
    pub(crate) log: Log,
    pub(crate) login_limiter: tokio::sync::Mutex<LoginLimiter>,
    /// Set to true by `POST /api/hub/stop`; the core then stops as on Ctrl+C.
    pub(crate) stop_requested: watch::Sender<bool>,
    /// The agents' MCP endpoint: its tools and the key of each running launch.
    pub(crate) agent_mcp: Arc<AgentMcp>,
    /// The session list.
    pub(crate) sessions: Arc<Sessions>,
    /// The mails other Hubs handed in lately (PRD-57).
    pub(crate) received: Received,
    /// The messages between sessions, and what other Hubs are asked for them.
    pub(crate) messages: Arc<Messages>,
    /// Turns true when the server stops; the event sockets then close (they outlive the HTTP
    /// connection they came from, so the graceful shutdown does not end them).
    pub(crate) closing: watch::Receiver<bool>,
    /// How many event sockets are open (or being opened); `stop` waits for none.
    pub(crate) sockets: watch::Sender<usize>,
    /// How many of those are a browser's (signed in with a cookie, not the CLI's token); the
    /// quota service reads the agents' quotas while there is one.
    pub(crate) browsers: watch::Sender<usize>,
    /// The event sockets of other Hubs relaying this core (`relay=1` with the token,
    /// DESIGN-34 I2): how many, and whether this core pushes its own notices.
    pub(crate) relays: Relays,
    /// Whether each browser sign-in is locked (PRD-27); empty at start, so all are.
    pub(crate) locks: Locks,
    /// The passkey challenge of each browser sign-in (PRD-27); empty at start.
    pub(crate) passkey_challenges: Challenges,
    /// Web Push (PRD-25): the subscriptions, the VAPID key, sending.
    pub(crate) push: Arc<Push>,
    /// The remote machines (PRD-33) and their connections.
    pub(crate) machines: Arc<Machines>,
    /// The file transfers' way to the machines (PRD-39).
    pub(crate) datalinks: DataLinks,
    /// The queue of file transfers between machines (PRD-39 C3b), with the engine that runs
    /// them and both ends of each.
    pub(crate) transfers: Transfers,
    /// The events of the connected machines (PRD-33), for the event sockets.
    pub(crate) relay: Relay,
    /// The host key checks waiting for the user (PRD-33); empty at start.
    pub(crate) probes: Probes,
    /// The jobs adding (or redeploying) a machine that are under way (PRD-33).
    pub(crate) add_jobs: Jobs,
    /// This machine's own update (PRD-35).
    pub(crate) self_update: SelfUpdate,
    /// The update batch the browser asked for (PRD-35).
    pub(crate) updates: Updates,
    /// What the file routes keep (PRD-37).
    pub(crate) files: Files,
    /// The sign-ins to the agents' accounts (PRD-45).
    pub(crate) sign_ins: SignIns,
    /// The plugin marketplaces, the installed plugins and the jobs that change them (PRD-53).
    pub(crate) plugins: Plugins,
    pub(crate) project_plugins: ProjectPlugins,
}

impl AppState {
    /// Logs what went wrong and returns the 500 to send. `context` and `err` must not hold
    /// secrets.
    pub(crate) fn internal(&self, context: &str, err: impl std::fmt::Display) -> ApiError {
        self.log.error(&format!("{context}: {err}"));
        ApiError::internal()
    }

    pub fn config(&self) -> &ServerConfig {
        &self.config
    }
}

async fn fallback(State(state): State<Arc<AppState>>, method: Method, uri: Uri) -> Response {
    if guard::is_api_path(uri.path()) {
        return ApiError::not_found().into_response();
    }
    state.web.respond(&method, uri.path()).await
}

async fn method_not_allowed() -> ApiError {
    ApiError::method_not_allowed()
}

/// How long the client of a refused request may send nothing before its connection is let go.
const REFUSED_IDLE: Duration = Duration::from_secs(1);

/// How long the body of a refused request is read at most.
const REFUSED_LIMIT: Duration = Duration::from_secs(3);

/// Every request's body but a streamed upload's (whose route sets a limit if it needs one;
/// a file's has none, decision 10) is at most [`body_limit_of`] its path: a longer
/// `Content-Length` is turned away here, and a body that turns out longer fails whoever reads it,
/// which answers 413.
async fn body_limit(req: Request, next: Next) -> Response {
    if guard::is_upload_request(req.method(), req.uri().path(), req.headers()) {
        return next.run(req).await;
    }
    let limit = body_limit_of(req.uri().path());
    let declared = req
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|len| len > limit as u64) {
        tokio::spawn(read_away(req.into_body()));
        return ApiError::payload_too_large().into_response();
    }
    next.run(req.map(|body| Body::new(Limited::new(body, limit))))
        .await
}

/// Reads the body of a request already refused, and throws it away; the answer does not wait for
/// it. Bytes that come after the connection is closed reset it, and the client's system may then
/// drop what it has not read of the answer (Windows does).
async fn read_away(body: Body) {
    let mut data = body.into_data_stream();
    let read = async {
        while let Ok(Some(Ok(_))) = tokio::time::timeout(REFUSED_IDLE, data.next()).await {}
    };
    let _ = tokio::time::timeout(REFUSED_LIMIT, read).await;
}

/// The most bytes the body of a request to `path` may have. The forward asks it too, with the path
/// this core got, so a request for another machine may be as large as one for this core.
pub(crate) fn body_limit_of(path: &str) -> usize {
    if takes_messages(path) || takes_a_prompt(path) {
        MESSAGE_BODY_LIMIT
    } else {
        BODY_LIMIT
    }
}

/// `/api/agents/<id>/prompt`, here or on another machine.
fn takes_a_prompt(path: &str) -> bool {
    machines::forward::raw_rest(path)
        .or_else(|| path.strip_prefix("/api/"))
        .is_some_and(|rest| {
            matches!(
                rest.split('/').collect::<Vec<_>>().as_slice(),
                ["agents", _, "prompt"]
            )
        })
}

fn takes_messages(path: &str) -> bool {
    path == agent_mcp::MCP_PATH
        || (path.starts_with(sessions_api::SESSIONS_PATH) && path.ends_with("/mail"))
        // The answer may be the whole list of sessions.
        || path.starts_with(REQUESTS_PATH)
}

/// The body extractors answer 413 in plain text; give it the API's error body.
async fn json_413(resp: Response) -> Response {
    let is_json = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|v| v.as_bytes().starts_with(b"application/json"));
    if resp.status() == StatusCode::PAYLOAD_TOO_LARGE && !is_json {
        return ApiError::payload_too_large().into_response();
    }
    resp
}

/// `HUB_TEST_HANG`: API requests never get an answer.
async fn hang_hook(State(state): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    if state.config.hooks.hang() && guard::is_api_path(req.uri().path()) {
        std::future::pending::<()>().await;
    }
    next.run(req).await
}

pub(crate) fn router(state: Arc<AppState>) -> Router {
    // The last layer added runs first.
    Router::new()
        .route(auth::STATE_PATH, get(auth::state))
        .route(auth::LOGIN_PATH, post(auth::login))
        .route(auth::LOGOUT_PATH, post(auth::logout))
        .route(hub::HUB_PATH, get(hub::info))
        .route(hub::STOP_PATH, post(hub::stop))
        .route(hub::UPDATE_PATH, post(hub::update).get(hub::update_state))
        .route(agent_mcp::MCP_PATH, post(agent_mcp::handle))
        .merge(agents::routes())
        .merge(sign_ins::api::routes())
        .merge(plugins::api::routes())
        .merge(crate::prompts::routes())
        .merge(dirs::routes())
        .merge(files::routes())
        .merge(sessions_api::routes())
        .merge(quotas::api::routes())
        .merge(events::routes())
        .merge(pictures::api::routes())
        .merge(attachments::api::routes())
        .merge(lock::routes())
        .merge(devices::routes())
        .merge(passkey::routes())
        .merge(push::api::routes())
        .merge(machines::api::routes())
        .merge(machines::forward::routes())
        .merge(crate::launches::routes())
        .merge(crate::messages::requests::routes())
        .merge(update_api::routes())
        .merge(crate::transfers::api::routes())
        .fallback(fallback)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(from_fn_with_state(state.clone(), auth::gate))
        .layer(axum::middleware::from_fn(body_limit))
        .layer(from_fn_with_state(state.clone(), guard::middleware))
        .layer(map_response(json_413))
        // Only when the route set none: the picture page sets its own (ADR-24-4). Every other
        // response gets this one.
        .layer(SetResponseHeaderLayer::if_not_present(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(CSP),
        ))
        .layer(from_fn_with_state(state.clone(), hang_hook))
        .with_state(state)
}

pub struct RunningServer {
    addr: SocketAddr,
    web_found: bool,
    stop: Option<oneshot::Sender<()>>,
    stop_requested: watch::Receiver<bool>,
    /// Set by `stop`: closes the event sockets.
    closing: watch::Sender<bool>,
    /// How many event sockets are open.
    sockets: watch::Receiver<usize>,
    /// `AppState::relays` and `AppState::browsers`, for tests.
    #[cfg(feature = "test-hooks")]
    counts: (watch::Receiver<usize>, watch::Receiver<usize>),
    /// The file watches, for tests.
    #[cfg(feature = "test-hooks")]
    file_watch: Arc<files::watch::FileWatch>,
    /// The transfer parts kept in memory, for tests.
    #[cfg(feature = "test-hooks")]
    transfer_parts: Arc<files::transfer::target::Parts>,
    sessions: Arc<Sessions>,
    agent_mcp: Arc<AgentMcp>,
    machines: Arc<Machines>,
    /// `AppState::datalinks`, for tests.
    #[cfg(feature = "test-hooks")]
    datalinks: DataLinks,
    /// The state, for the tests of the transfer engine.
    #[cfg(feature = "test-hooks")]
    transfers: Weak<AppState>,
    /// The queue of transfers, whose engines stop with the server.
    queue: Transfers,
    relay: Relay,
    sign_ins: SignIns,
    plugins: Plugins,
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
        self.machines.clone()
    }

    pub fn relay(&self) -> Relay {
        self.relay.clone()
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
        *self.counts.0.borrow()
    }

    /// How many browsers count for the quota service now (`AppState::browsers`).
    #[cfg(feature = "test-hooks")]
    pub fn browsers(&self) -> usize {
        *self.counts.1.borrow()
    }

    /// How many folders the system watches for the file watches now: folders on Linux,
    /// first-level folders or drive roots on Windows.
    #[cfg(feature = "test-hooks")]
    pub fn watched_dirs(&self) -> usize {
        self.file_watch.watched_dirs()
    }

    /// How many file ids of transfers this core keeps a part's state for.
    #[cfg(feature = "test-hooks")]
    pub fn transfer_parts_kept(&self) -> usize {
        self.transfer_parts.kept()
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
        self.relay.shutdown();
        self.machines.shutdown().await;
        // The caller may drop the runtime next, which would cut a socket off before its close
        // frame went out.
        let mut sockets = self.sockets.clone();
        let sockets_closed = tokio::time::timeout(STOP_GRACE, async move {
            // Err: every socket and the server are gone already.
            let _ = sockets.wait_for(|open| *open == 0).await;
        });
        let (served, _, (), ()) = tokio::join!(
            tokio::time::timeout(STOP_GRACE, &mut self.task),
            sockets_closed,
            // Waited for, as the caller may drop the runtime next: their CLIs must be gone by
            // then.
            self.sign_ins.shutdown(),
            self.plugins.shutdown()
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
    let log = Log::new(&config.data_dir);
    let db = Db::new(conn);
    let render_html: Arc<dyn AgentTool> = Arc::new(RenderHtml::new(
        db.clone(),
        config.clock.clone(),
        config.hooks.picture_save_fail(),
    ));
    let (browsers_tx, browsers) = watch::channel(0);
    let relays = Relays::new(browsers_tx.clone(), config.hooks.relay_grace());
    let messages = Arc::new(Messages::new(
        config.computer_name.clone(),
        log.clone(),
        relays.clone(),
        config.hooks.mail_wait(),
        config.hooks.request_wait(),
    ));
    let agent_mcp = Arc::new(AgentMcp::new(
        config.data_dir.clone(),
        addr.port(),
        config.hooks.version().to_string(),
        log.clone(),
        vec![
            render_html,
            Arc::new(ListSessions(messages.clone())),
            Arc::new(SendMessage(messages.clone())),
        ],
    ));
    // Done before serving, when no agent runs yet, so it never races the first requests.
    if let Err(e) =
        pictures::cleanup_once(&db, &*config.clock, &config.data_dir, &HashSet::new()).await
    {
        log.error(&e);
    }
    pictures::start_cleanup(
        db.clone(),
        config.clock.clone(),
        config.data_dir.clone(),
        agent_mcp.clone(),
        log.clone(),
    );
    let push = Arc::new(Push::new(db.clone(), log.clone(), config.clock.clone()));
    let (notices_tx, notices) = tokio::sync::mpsc::unbounded_channel();
    let kinds = Kinds::new(hub_agent::adapters::ALL);
    let mut sessions = Sessions::new(
        db.clone(),
        log.clone(),
        config.clock.clone(),
        config.agent_env(),
        config.hooks.session_driver(),
        config.hooks.git(),
        config.data_dir.join(attachments::DIR),
        kinds.clone(),
    )
    // Every start of an agent gets a launch ticket: its key for `/mcp`, and the guide.
    .with_agent_mcp(agent_mcp.clone())
    // Needs you, done and failed go to the notifier, which pushes them (PRD-25).
    .with_notices(notices_tx);
    if let Some(capacity) = config.hooks.events_capacity() {
        sessions = sessions.with_bus_capacity(capacity);
    }
    let sessions = Arc::new(sessions);
    messages.set_sessions(&sessions);
    sessions.start_quotas(QuotaSettings {
        probe_dir: config.data_dir.join("quota-probe"),
        reader_override: config.hooks.quota_reader(),
        idle: config.hooks.quota_idle(),
        browsers,
        #[cfg(feature = "test-hooks")]
        read_starts: config.hooks.quota_starts.clone(),
    });
    // Before any request: the first list already holds each session's last known folder.
    sessions
        .start_folders(config.hooks.folders_poll())
        .await
        .map_err(io::Error::other)?;
    let machines = {
        let rows = machines::load(&db).await.map_err(io::Error::other)?;
        let ssh = config
            .hooks
            .ssh(config.data_dir.clone(), config.askpass_exe.clone());
        // Weak: the bus is the session list's, which must not outlive the server for this.
        let bus = Arc::downgrade(&sessions);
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
                    if let Some(sessions) = bus.upgrade() {
                        sessions.publish(kind, None, data);
                    }
                }),
                start_wait: config.hooks.remote_start_wait(),
                data_links: true,
                releases: Some(config.updater.clone()),
            },
        ))
    };
    messages.set_machines((*machines).clone());
    // The relays give the notifier the notices of this Hub's sessions on the remote machines
    // (DESIGN-34 I3).
    let (remote_tx, remote) = tokio::sync::mpsc::unbounded_channel();
    push::notifier::spawn(
        &sessions,
        push.clone(),
        notices,
        push::notifier::Inputs {
            remote,
            machines: (*machines).clone(),
        },
    );
    // Before the machines connect: it follows their states from the bus.
    let relay = Relay::start(
        (*machines).clone(),
        &sessions,
        remote_tx,
        messages.clone(),
        browsers_tx.subscribe(),
        config
            .hooks
            .events_capacity()
            .unwrap_or(crate::sessions::BUS_CAPACITY),
    );
    let (closing, closing_rx) = watch::channel(false);
    let (sockets_tx, sockets) = watch::channel(0);
    let probes = Probes::new(config.clock.clone());
    #[cfg(feature = "test-hooks")]
    let counts = (relays.count(), browsers_tx.subscribe());
    let self_update = SelfUpdate::new(config.updater.clone());
    let plan = update_api::read_plan(&config.data_dir, &log);
    let files = {
        // Weak, as for the machines: the bus must not outlive the server for this.
        let bus = Arc::downgrade(&sessions);
        Files::new(
            log.clone(),
            files::TrashSetup {
                db: db.clone(),
                clock: config.clock.clone(),
                data_dir: config.data_dir.clone(),
                home: config.home.clone(),
                volumes: Arc::new(files::trash::RealVolumes),
                publish: Arc::new(move |kind: &str, data: serde_json::Value| {
                    if let Some(sessions) = bus.upgrade() {
                        sessions.publish(kind, None, data);
                    }
                }),
            },
        )
    };
    #[cfg(feature = "test-hooks")]
    files.jobs.with_item_delay(config.hooks.job_item_delay);
    // Started before serving, as for the pictures; here because it needs the trash.
    files::trash::cleanup::at_start(&files.trash).await;
    files::trash::cleanup::start_cleanup(Arc::downgrade(&files.trash));
    files::transfer::target::start_cleanup(db.clone(), config.clock.clone(), log.clone()).await;
    files::watch::start(
        &files.watch,
        Arc::downgrade(&sessions),
        config.clock.clone(),
        config.hooks.watch_sweep(),
        closing_rx.clone(),
    );
    #[cfg(feature = "test-hooks")]
    let file_watch = files.watch.clone();
    #[cfg(feature = "test-hooks")]
    let transfer_parts = files.transfer_parts.clone();
    let datalinks = DataLinks::new((*machines).clone(), config.hooks.version().to_string());
    let sign_ins = {
        // Weak, as for the machines: the bus must not outlive the server for this.
        let weak = Arc::downgrade(&sessions);
        SignIns::new(
            log.clone(),
            sign_ins::Settings {
                limit: config.hooks.sign_in_limit(),
                keep: config.hooks.sign_in_keep(),
                on_success: Arc::new(move |agent_id: &str| {
                    if let Some(sessions) = weak.upgrade() {
                        sessions.quotas().account_changed(agent_id);
                        let data = serde_json::json!({ "agentId": agent_id });
                        sessions.publish("agent.account", None, data);
                    }
                }),
            },
        )
    };
    let plugins = {
        // Weak, as for the machines: the bus must not outlive the server for this.
        let bus = Arc::downgrade(&sessions);
        Plugins::start(plugins::service::Settings {
            data_dir: config.data_dir.clone(),
            agent_env: config.agent_env(),
            kinds: kinds.clone(),
            drivers: config.hooks.plugin_drivers(),
            db: db.clone(),
            clock: config.clock.clone(),
            log: log.clone(),
            git: config.hooks.git(),
            limit: config.hooks.plugin_job_limit(),
            settle_limit: config.hooks.plugin_settle_limit(),
            sync: config.hooks.plugin_sync(),
            keep: config.hooks.plugin_job_keep(),
            publish: Arc::new(move |kind: &str, data: serde_json::Value| {
                if let Some(sessions) = bus.upgrade() {
                    sessions.publish(kind, None, data);
                }
            }),
        })
        .await
        .map_err(io::Error::other)?
    };
    let project_plugins = ProjectPlugins::new(&plugins, sessions.folders().clone());
    project_plugins.start();
    sessions.set_project_plugins(project_plugins.clone());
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
            messages,
            received: Received::default(),
            agent_mcp: agent_mcp.clone(),
            web,
            config,
            kinds,
            login_limiter: tokio::sync::Mutex::default(),
            stop_requested: stop_tx,
            closing: closing_rx,
            sockets: sockets_tx,
            browsers: browsers_tx,
            relays,
            locks: Locks::default(),
            passkey_challenges: Challenges::default(),
            push,
            machines: machines.clone(),
            datalinks: datalinks.clone(),
            transfers,
            relay: relay.clone(),
            probes,
            add_jobs: Jobs::default(),
            self_update,
            updates: Updates::new(plan.clone()),
            files,
            sign_ins: sign_ins.clone(),
            plugins: plugins.clone(),
            project_plugins,
        }
    });
    #[cfg(feature = "test-hooks")]
    let transfers = Arc::downgrade(&state);
    let app = router(state.clone());
    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = stopped.await;
            })
            .await
    });
    // After the routes are up; no machine waits for another.
    machines.connect_all();
    // Taken before `start_up`: a transfer it carries on with may end before a task would get
    // to subscribe.
    push::notifier::spawn_transfers(
        state.push.clone(),
        state.transfers.notices(),
        (*state.machines).clone(),
        state.closing.clone(),
    );
    // After the machines start connecting: a transfer waits for one that is not there yet.
    state.transfers.start_up().await;
    state.transfers.start_cleanup();
    let queue = state.transfers.clone();
    // Before the takeover, which may find a result to say.
    update_api::follow_local(state.clone());
    if let Some(plan) = plan {
        update_api::carry_on(state.clone(), plan);
    }
    // In the background: only `GET /api/hub/update` waits for it.
    tokio::spawn(async move { state.self_update.take_over().await });
    Ok(RunningServer {
        queue,
        addr,
        web_found,
        stop: Some(stop),
        stop_requested,
        closing,
        sockets,
        #[cfg(feature = "test-hooks")]
        counts,
        #[cfg(feature = "test-hooks")]
        file_watch,
        #[cfg(feature = "test-hooks")]
        transfer_parts,
        sessions,
        agent_mcp,
        machines,
        #[cfg(feature = "test-hooks")]
        datalinks,
        #[cfg(feature = "test-hooks")]
        transfers,
        relay,
        sign_ins,
        plugins,
        task,
    })
}

#[cfg(test)]
mod tests;
