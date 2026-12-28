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
pub mod updater;

use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub use hub_base::testing::{
    Client, JSON, Resp, START, Socket, askpass_exe, bind, files_under, next, origin, raw,
    read_message, req, sign_in, try_connect,
};
use hub_core::clock::ManualClock;
use hub_core::server::{RunningServer, ServerConfig, TestHooks, serve};
use hub_core::store;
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
    /// `TestHooks::events_capacity` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub events_capacity: Option<usize>,
    /// `TestHooks::events_ping` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub events_ping: Option<Duration>,
    /// `ServerConfig::proxy_origins`. Takes effect on `restart()`.
    pub proxy_origins: Vec<hub_core::config::ProxyOrigin>,
    /// `TestHooks::git` (with the `test-hooks` feature only): `Some("")` is as if there were no
    /// git. Takes effect on `restart()`.
    pub git: Option<PathBuf>,
    /// `TestHooks::folders_poll` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub folders_poll: Option<Duration>,
    /// `TestHooks::watch_sweep` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub watch_sweep: Option<Duration>,
    /// `TestHooks::upload_idle` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub upload_idle: Option<Duration>,
    /// `TestHooks::upload_throttle` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub upload_throttle: Option<u64>,
    /// `TestHooks::job_item_delay` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub job_item_delay: Option<Duration>,
    /// `TestHooks::transfer_item_delay` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub transfer_item_delay: Option<Duration>,
    /// `TestHooks::quota_idle` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub quota_idle: Option<Duration>,
    /// `TestHooks::quota_script` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub quota_script: Option<PathBuf>,
    /// `TestHooks::quota_starts` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    #[cfg(feature = "test-hooks")]
    pub quota_starts: Option<hub_core::server::ReadStarts>,
    /// `TestHooks::sign_in_limit` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub sign_in_limit: Option<Duration>,
    /// `TestHooks::sign_in_keep` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub sign_in_keep: Option<Duration>,
    /// `TestHooks::plugin_drivers`. Takes effect on `restart()`.
    #[cfg(feature = "test-hooks")]
    pub plugin_drivers: Option<hub_core::server::PluginDrivers>,
    /// `TestHooks::plugin_job_limit` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub plugin_job_limit: Option<Duration>,
    /// `TestHooks::plugin_settle_limit` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub plugin_settle_limit: Option<Duration>,
    /// `TestHooks::plugin_sync` (with the `test-hooks` feature only); `None` is an hour, so that
    /// no test is asked for more than it expects. Takes effect on `restart()`.
    pub plugin_sync: Option<Duration>,
    /// `TestHooks::plugin_job_keep` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub plugin_job_keep: Option<Duration>,
    /// `TestHooks::picture_save_fail` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub picture_save_fail: bool,
    /// `TestHooks::lock_idle_secs` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub lock_idle_secs: Option<i64>,
    /// `TestHooks::ssh_config` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub ssh_config: Option<PathBuf>,
    /// `TestHooks::remote_start_wait` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub remote_start_wait: Option<Duration>,
    /// `TestHooks::relay_grace` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub relay_grace: Option<Duration>,
    /// `TestHooks::relay_pong_timeout` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub relay_pong_timeout: Option<Duration>,
    /// `TestHooks::mail_wait` (with the `test-hooks` feature only). Takes effect on `restart()`.
    pub mail_wait: Option<Duration>,
    /// `TestHooks::request_wait` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub request_wait: Option<Duration>,
    /// `TestHooks::version` (with the `test-hooks` feature only): the version `GET /api/hub`
    /// reports. Takes effect on `restart()`.
    pub version: Option<String>,
    /// `TestHooks::install_base` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub install_base: Option<String>,
    /// `TestHooks::add_hub_id` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub add_hub_id: Option<String>,
    /// `TestHooks::ssh_programs` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    pub ssh_programs: Option<(PathBuf, PathBuf)>,
    /// `TestHooks::add_hold` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    #[cfg(feature = "test-hooks")]
    pub add_hold: Option<Arc<tokio::sync::Semaphore>>,
    /// `TestHooks::carry_on_hold` (with the `test-hooks` feature only). Takes effect on
    /// `restart()`.
    #[cfg(feature = "test-hooks")]
    pub carry_on_hold: Option<Arc<tokio::sync::Notify>>,
    /// `ServerConfig::updater`; the same one serves again on `restart()`.
    pub updater: Arc<updater::FakeUpdater>,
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
            #[cfg(feature = "test-hooks")]
            plugin_drivers: None,
            plugin_job_limit: None,
            plugin_settle_limit: None,
            plugin_sync: None,
            plugin_job_keep: None,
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
            updater: Arc::default(),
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
        TestHooks {
            session_script: self.session_script.clone(),
            events_capacity: self.events_capacity,
            events_ping: self.events_ping,
            git: self.git.clone(),
            folders_poll: self.folders_poll,
            watch_sweep: self.watch_sweep,
            upload_idle: self.upload_idle,
            upload_throttle: self.upload_throttle,
            job_item_delay: self.job_item_delay,
            transfer_item_delay: self.transfer_item_delay,
            quota_idle: self.quota_idle,
            quota_script: self.quota_script.clone(),
            quota_starts: self.quota_starts.clone(),
            sign_in_limit: self.sign_in_limit,
            sign_in_keep: self.sign_in_keep,
            plugin_drivers: self.plugin_drivers.clone(),
            plugin_job_limit: self.plugin_job_limit,
            plugin_settle_limit: self.plugin_settle_limit,
            plugin_sync: self.plugin_sync.or(Some(Duration::from_secs(60 * 60))),
            plugin_job_keep: self.plugin_job_keep,
            picture_save_fail: self.picture_save_fail,
            lock_idle_secs: self.lock_idle_secs,
            ssh_config: self.ssh_config.clone(),
            remote_start_wait: self.remote_start_wait,
            relay_grace: self.relay_grace,
            relay_pong_timeout: self.relay_pong_timeout,
            mail_wait: self.mail_wait,
            request_wait: self.request_wait,
            version: self.version.clone(),
            install_base: self.install_base.clone(),
            add_hub_id: self.add_hub_id.clone(),
            ssh_programs: self.ssh_programs.clone(),
            add_hold: self.add_hold.clone(),
            carry_on_hold: self.carry_on_hold.clone(),
            ..TestHooks::default()
        }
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

    /// `RunningServer::data_stream_for_test`.
    #[cfg(feature = "test-hooks")]
    pub fn data_stream(
        &self,
        id: &str,
        method: &str,
        path: &str,
        body: Vec<u8>,
    ) -> Result<(u16, Vec<u8>, u16), String> {
        let server = self.server.as_ref().unwrap();
        self.rt
            .block_on(server.data_stream_for_test(id, method, path, body))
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
