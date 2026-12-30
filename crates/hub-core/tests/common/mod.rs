//! A core served in-process on a free port, and the helpers of `hub_base::testing`.

// No test file uses all of it.
#![allow(dead_code, unused_imports)]

pub mod live;
#[cfg(feature = "test-hooks")]
pub mod machines;
#[cfg(feature = "test-hooks")]
pub mod messages;
#[cfg(feature = "test-hooks")]
pub mod plugins;
#[cfg(feature = "test-hooks")]
pub mod push;
pub mod quota;
#[cfg(feature = "test-hooks")]
pub mod remote;
#[cfg(feature = "test-hooks")]
pub mod services;
pub mod updater;

use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub use hub_base::testing::{
    Client, JSON, Resp, START, Socket, asker, askpass_exe, bind, files_under, next, origin, raw,
    read_message, req, sign_in, try_connect,
};
use hub_core::agent_mcp::LaunchTicket;
use hub_core::clock::ManualClock;
use hub_core::server::{RunningServer, ServerConfig, TestHooks, serve};
use hub_core::store;
use hub_platform::pty::FakePtyHost;
use serde_json::Value;
use sha2::{Digest, Sha256};

pub struct TestCore {
    pub rt: tokio::runtime::Runtime,
    pub dir: tempfile::TempDir,
    pub clock: Arc<ManualClock>,
    /// The same as `Client::port`, which a `move` closure can only take with the whole core.
    pub port: u16,
    client: Client,
    server: Option<RunningServer>,
    /// Serve as if the home folder could not be found.
    pub no_home: bool,
    /// `HUB_TEST_SESSION_SCRIPT`: read every agent's sessions through the script driver on
    /// this file (with the `test-hooks` feature only). Takes effect on `restart()`.
    pub session_script: Option<PathBuf>,
    /// `BaseHooks::events_capacity` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub events_capacity: Option<usize>,
    /// `BaseHooks::events_ping` (with the `test-hooks` feature only). Takes effect on `restart()`.
    pub events_ping: Option<Duration>,
    /// `ServerConfig::proxy_origins`. Takes effect on `restart()`.
    pub proxy_origins: Vec<hub_core::config::ProxyOrigin>,
    /// `git` of `hub_sessions::Hooks` and `hub_plugins::Hooks` (with the `test-hooks` feature
    /// only): `Some("")` is as if there were no git. Takes effect on `restart()`.
    pub git: Option<PathBuf>,
    /// `hub_sessions::Hooks::folders_poll` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub folders_poll: Option<Duration>,
    /// `hub_files::Hooks::watch_sweep` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub watch_sweep: Option<Duration>,
    /// `BaseHooks::upload_idle` (with the `test-hooks` feature only). Takes effect on `restart()`.
    pub upload_idle: Option<Duration>,
    /// `hub_files::Hooks::upload_throttle` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub upload_throttle: Option<u64>,
    /// `hub_files::Hooks::job_item_delay` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub job_item_delay: Option<Duration>,
    /// `hub_transfers::Hooks::transfer_item_delay` (with the `test-hooks` feature only). Takes
    /// effect on `restart()`.
    pub transfer_item_delay: Option<Duration>,
    /// `hub_sessions::Hooks::quota_idle` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub quota_idle: Option<Duration>,
    /// `hub_sessions::Hooks::quota_script` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub quota_script: Option<PathBuf>,
    /// `hub_sessions::Hooks::quota_starts` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    #[cfg(feature = "test-hooks")]
    pub quota_starts: Option<hub_core::server::ReadStarts>,
    /// `hub_sessions::Hooks::sign_in_limit` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub sign_in_limit: Option<Duration>,
    /// `hub_sessions::Hooks::sign_in_keep` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub sign_in_keep: Option<Duration>,
    /// `hub_sessions::Hooks::tool_wait` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub tool_wait: Option<Duration>,
    /// `hub_plugins::Hooks::drivers`. Takes effect on `restart()`.
    #[cfg(feature = "test-hooks")]
    pub plugin_drivers: Option<hub_core::server::PluginDrivers>,
    /// `hub_plugins::Hooks::job_limit` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub plugin_job_limit: Option<Duration>,
    /// `hub_plugins::Hooks::settle_limit` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub plugin_settle_limit: Option<Duration>,
    /// `hub_plugins::Hooks::sync` (with the `test-hooks` feature only); `None` is an hour, so that
    /// no test is asked for more than it expects. Takes effect on `restart()`.
    pub plugin_sync: Option<Duration>,
    /// `hub_plugins::Hooks::job_keep` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub plugin_job_keep: Option<Duration>,
    /// `hub_plugins::Hooks::auto_updates` (with the `test-hooks` feature only); `None` is off, for
    /// the reason `plugin_sync` gives. Takes effect on `restart()`.
    pub plugin_auto: Option<bool>,
    /// `hub_sessions::Hooks::picture_save_fail` (with the `test-hooks` feature only). Takes effect
    /// on `restart()`.
    pub picture_save_fail: bool,
    /// `BaseHooks::lock_idle_secs` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub lock_idle_secs: Option<i64>,
    /// `hub_machines::Hooks::ssh_config` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub ssh_config: Option<PathBuf>,
    /// `hub_machines::Hooks::remote_start_wait` (with the `test-hooks` feature only). Takes effect
    /// on `restart()`.
    pub remote_start_wait: Option<Duration>,
    /// `hub_machines::Hooks::relay_grace` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub relay_grace: Option<Duration>,
    /// `hub_machines::Hooks::relay_pong_timeout` (with the `test-hooks` feature only). Takes effect
    /// on `restart()`.
    pub relay_pong_timeout: Option<Duration>,
    /// `hub_machines::Hooks::mail_wait` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub mail_wait: Option<Duration>,
    /// `hub_machines::Hooks::request_wait` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub request_wait: Option<Duration>,
    /// `BaseHooks::version` (with the `test-hooks` feature only): the version `GET /api/hub`
    /// reports. Takes effect on `restart()`.
    pub version: Option<String>,
    /// `hub_machines::Hooks::install_base` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub install_base: Option<String>,
    /// `hub_machines::Hooks::add_hub_id` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub add_hub_id: Option<String>,
    /// `hub_machines::Hooks::ssh_programs` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub ssh_programs: Option<(PathBuf, PathBuf)>,
    /// `hub_machines::Hooks::add_hold` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    #[cfg(feature = "test-hooks")]
    pub add_hold: Option<Arc<tokio::sync::Semaphore>>,
    /// `hub_machines::Hooks::carry_on_hold` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    #[cfg(feature = "test-hooks")]
    pub carry_on_hold: Option<Arc<tokio::sync::Notify>>,
    /// `hub_services::Hooks::services`: `None` is what the Hub offers. Takes effect on `restart()`.
    #[cfg(feature = "test-hooks")]
    pub services: Option<Vec<hub_services::Service>>,
    /// `ServerConfig::updater`; the same one serves again on `restart()`.
    pub updater: Arc<updater::FakeUpdater>,
    pub pty: FakePtyHost,
}

/// The key and guide of an agent that starts for `session` in `cwd`.
pub fn launch(core: &TestCore, session: &str, cwd: &Path) -> LaunchTicket {
    core.rt.block_on(
        core.agent_mcp()
            .prepare_launch(asker(session, cwd), None, None),
    )
}

impl TestCore {
    /// `web`: files to put in the web folder, as (relative path, content). Agents live in a home
    /// folder of their own (`home()`), and CLIs are looked for only in `bin()`, which starts
    /// empty.
    pub fn start(web: &[(&str, &str)]) -> TestCore {
        let dir = tempfile::tempdir().unwrap();
        for sub in ["data", "web", "home", "bin"] {
            std::fs::create_dir_all(dir.path().join(sub)).unwrap();
        }
        let web_dir = dir.path().join("web");
        for (path, content) in web {
            let p = web_dir.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, content).unwrap();
        }
        let rt = tokio::runtime::Runtime::new().unwrap();
        let clock = Arc::new(ManualClock::new(START));
        let mut core = TestCore {
            rt,
            dir,
            clock,
            port: 0,
            client: Client {
                port: 0,
                token: "test-token-0123456789".to_string(),
            },
            server: None,
            no_home: false,
            session_script: None,
            events_capacity: None,
            events_ping: None,
            proxy_origins: vec![],
            git: None,
            folders_poll: None,
            watch_sweep: None,
            upload_idle: None,
            upload_throttle: None,
            job_item_delay: None,
            transfer_item_delay: None,
            quota_idle: None,
            quota_script: None,
            #[cfg(feature = "test-hooks")]
            quota_starts: None,
            sign_in_limit: None,
            sign_in_keep: None,
            tool_wait: None,
            #[cfg(feature = "test-hooks")]
            plugin_drivers: None,
            plugin_job_limit: None,
            plugin_settle_limit: None,
            plugin_sync: None,
            plugin_job_keep: None,
            plugin_auto: None,
            picture_save_fail: false,
            lock_idle_secs: None,
            ssh_config: None,
            remote_start_wait: None,
            relay_grace: None,
            relay_pong_timeout: None,
            mail_wait: None,
            request_wait: None,
            version: None,
            install_base: None,
            add_hub_id: None,
            ssh_programs: None,
            #[cfg(feature = "test-hooks")]
            add_hold: None,
            #[cfg(feature = "test-hooks")]
            carry_on_hold: None,
            #[cfg(feature = "test-hooks")]
            services: None,
            updater: Arc::default(),
            pty: FakePtyHost::default(),
        };
        core.serve();
        core
    }

    fn serve(&mut self) {
        self.serve_on(0);
    }

    /// Serves on `port`, or a new one with 0.
    fn serve_on(&mut self, port: u16) {
        let data = self.data_dir();
        let config = ServerConfig {
            data_dir: data.clone(),
            web_dir: self.web_dir(),
            token: self.token.clone(),
            clock: self.clock.clone(),
            home: (!self.no_home).then(|| self.home()),
            search_path: Some(self.bin().into_os_string()),
            hooks: self.hooks(),
            proxy_origins: self.proxy_origins.clone(),
            askpass_exe: askpass_exe(),
            updater: self.updater.clone(),
            pty: Arc::new(self.pty.clone()),
            computer_name: "TEST-PC".to_string(),
        };
        let server = self.rt.block_on(async {
            let listener = bind(port).await;
            let conn = store::open(&data).unwrap();
            serve(listener, conn, config).await.unwrap()
        });
        self.port = server.local_addr().port();
        self.client.port = self.port;
        self.server = Some(server);
    }

    #[cfg(feature = "test-hooks")]
    fn hooks(&self) -> TestHooks {
        let mut hooks = TestHooks::default();
        hooks.base.events_capacity = self.events_capacity;
        hooks.base.events_ping = self.events_ping;
        hooks.base.upload_idle = self.upload_idle;
        hooks.base.lock_idle_secs = self.lock_idle_secs;
        hooks.base.version = self.version.clone();
        hooks.files.watch_sweep = self.watch_sweep;
        hooks.files.upload_throttle = self.upload_throttle;
        hooks.files.job_item_delay = self.job_item_delay;
        hooks.sessions.session_script = self.session_script.clone();
        hooks.sessions.folders_poll = self.folders_poll;
        hooks.sessions.quota_idle = self.quota_idle;
        hooks.sessions.quota_script = self.quota_script.clone();
        hooks.sessions.quota_starts = self.quota_starts.clone();
        hooks.sessions.sign_in_limit = self.sign_in_limit;
        hooks.sessions.sign_in_keep = self.sign_in_keep;
        hooks.sessions.tool_wait = self.tool_wait;
        hooks.sessions.picture_save_fail = self.picture_save_fail;
        hooks.sessions.git = self.git.clone();
        hooks.plugins.drivers = self.plugin_drivers.clone();
        hooks.plugins.job_limit = self.plugin_job_limit;
        hooks.plugins.settle_limit = self.plugin_settle_limit;
        hooks.plugins.sync = self.plugin_sync.or(Some(Duration::from_secs(60 * 60)));
        hooks.plugins.job_keep = self.plugin_job_keep;
        hooks.plugins.auto_updates = self.plugin_auto.or(Some(false));
        hooks.plugins.git = self.git.clone();
        hooks.machines.ssh_config = self.ssh_config.clone();
        hooks.machines.remote_start_wait = self.remote_start_wait;
        hooks.machines.relay_grace = self.relay_grace;
        hooks.machines.relay_pong_timeout = self.relay_pong_timeout;
        hooks.machines.mail_wait = self.mail_wait;
        hooks.machines.request_wait = self.request_wait;
        hooks.machines.install_base = self.install_base.clone();
        hooks.machines.add_hub_id = self.add_hub_id.clone();
        hooks.machines.ssh_programs = self.ssh_programs.clone();
        hooks.machines.add_hold = self.add_hold.clone();
        hooks.machines.carry_on_hold = self.carry_on_hold.clone();
        hooks.services.services = self.services.clone();
        hooks.transfers.transfer_item_delay = self.transfer_item_delay;
        hooks
    }

    #[cfg(not(feature = "test-hooks"))]
    fn hooks(&self) -> TestHooks {
        TestHooks::default()
    }

    /// Stops the server; `restart()` serves the same data folder again.
    pub fn stop(&mut self) {
        if let Some(server) = self.server.take() {
            self.rt.block_on(server.stop()).unwrap();
        }
    }

    /// Stops the server and serves the same data folder again, on a new port.
    pub fn restart(&mut self) {
        if let Some(server) = self.server.take() {
            self.rt.block_on(server.stop()).unwrap();
        }
        self.serve();
    }

    /// [`TestCore::restart`] on the same port, as a remote core installed again by hand is.
    pub fn restart_on_same_port(&mut self) {
        if let Some(server) = self.server.take() {
            self.rt.block_on(server.stop()).unwrap();
        }
        self.serve_on(self.port);
    }

    /// Ends the sessions as the core does when it stops (`Sessions::shutdown`); `restart()`
    /// and dropping the core do not.
    pub fn shutdown_sessions(&self) {
        self.rt
            .block_on(self.server.as_ref().unwrap().sessions().shutdown());
    }

    /// The agents' MCP endpoint, to get a key for `/mcp` with `prepare_launch`.
    pub fn agent_mcp(&self) -> Arc<hub_core::agent_mcp::AgentMcp> {
        self.server.as_ref().unwrap().agent_mcp()
    }

    /// The session list of the running core, to publish events on its bus.
    pub fn sessions(&self) -> Arc<hub_core::sessions::Sessions> {
        self.server.as_ref().unwrap().sessions()
    }

    pub fn relay(&self) -> hub_core::machines::relay::Relay {
        self.server.as_ref().unwrap().relay()
    }

    /// The remote machines of the running core.
    pub fn machines(&self) -> Arc<hub_core::machines::Machines> {
        self.server.as_ref().unwrap().machines()
    }

    /// `RunningServer::data_request_for_test`.
    #[cfg(feature = "test-hooks")]
    pub fn data_request(
        &self,
        id: &str,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<(u16, Vec<u8>, u16), String> {
        let server = self.server.as_ref().unwrap();
        self.rt
            .block_on(server.data_request_for_test(id, method, path, body))
    }

    /// How many event sockets another Hub relays this core through now (`relay=1`).
    #[cfg(feature = "test-hooks")]
    pub fn relays(&self) -> usize {
        self.server.as_ref().unwrap().relays()
    }

    /// How many browsers count for the quota service now.
    #[cfg(feature = "test-hooks")]
    pub fn browsers(&self) -> usize {
        self.server.as_ref().unwrap().browsers()
    }

    /// `RunningServer::run_transfer_for_test`: how the transfer ended.
    #[cfg(feature = "test-hooks")]
    pub fn run_transfer(
        &self,
        op: &str,
        from: &str,
        paths: Vec<String>,
        to: &str,
        dest: &str,
        no_trash: Option<&str>,
    ) -> String {
        let server = self.server.as_ref().unwrap();
        self.rt
            .block_on(server.run_transfer_for_test(op, from, paths, to, dest, no_trash))
    }

    /// `RunningServer::notify_stuck_for_test`.
    #[cfg(feature = "test-hooks")]
    pub fn notify_stuck_for_test(&self, id: &str) {
        let server = self.server.as_ref().unwrap();
        self.rt.block_on(server.notify_stuck_for_test(id));
    }

    /// `RunningServer::transfer_write_for_test`.
    #[cfg(feature = "test-hooks")]
    pub fn transfer_write(
        &self,
        m: &str,
        id: &str,
        dest: &str,
        offset: u64,
        len: u64,
        body: Vec<u8>,
    ) -> String {
        let server = self.server.as_ref().unwrap();
        self.rt
            .block_on(server.transfer_write_for_test(m, id, dest, offset, len, body))
    }

    /// How many file ids of transfers the core keeps a part's state for.
    #[cfg(feature = "test-hooks")]
    pub fn transfer_parts_kept(&self) -> usize {
        self.server.as_ref().unwrap().transfer_parts_kept()
    }

    /// How many folders the system watches for the file watches now.
    #[cfg(feature = "test-hooks")]
    pub fn watched_dirs(&self) -> usize {
        self.server.as_ref().unwrap().watched_dirs()
    }

    pub fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    /// The only folder searched for agent CLIs.
    pub fn bin(&self) -> PathBuf {
        self.dir.path().join("bin")
    }

    pub fn data_dir(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    pub fn web_dir(&self) -> PathBuf {
        self.dir.path().join("web")
    }

    pub fn db(&self) -> rusqlite::Connection {
        store::open(&self.data_dir()).unwrap()
    }

    pub fn set_password(&self, password: &str) {
        hub_core::auth::set_password(&mut self.db(), password).unwrap();
    }
}

impl Deref for TestCore {
    type Target = Client;

    fn deref(&self) -> &Client {
        &self.client
    }
}

impl DerefMut for TestCore {
    fn deref_mut(&mut self) -> &mut Client {
        &mut self.client
    }
}

impl Drop for TestCore {
    fn drop(&mut self) {
        if let Some(server) = self.server.take() {
            let _ = self.rt.block_on(server.stop());
        }
    }
}

/// The SHA-256 of `text`, in lowercase hexadecimal.
pub fn sha256(text: &str) -> String {
    let hash = Sha256::digest(text.as_bytes());
    hash.iter().map(|b| format!("{b:02x}")).collect()
}
