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
    Client, JSON, Resp, START, Socket, askpass_exe, bind, files_under, next, origin, raw,
    read_message, req, sign_in, try_connect,
};
use hub_core::agent_mcp::LaunchTicket;
use hub_core::clock::ManualClock;
use hub_core::server::{RunningServer, ServerConfig, TestHooks, serve};
use hub_core::store;
pub use hub_live::testing::asker;
use hub_platform::pty::FakePtyHost;
use serde_json::Value;
use sha2::{Digest, Sha256};

pub struct TestCore {
    pub rt: tokio::runtime::Runtime,
    pub dir: tempfile::TempDir,
    pub clock: Arc<ManualClock>,
    pub port: u16,
    client: Client,
    server: Option<RunningServer>,
    pub no_home: bool,
    pub session_script: Option<PathBuf>,
    pub events_capacity: Option<usize>,
    pub events_ping: Option<Duration>,
    pub proxy_origins: Vec<hub_core::config::ProxyOrigin>,
    pub git: Option<PathBuf>,
    pub folders_poll: Option<Duration>,
    pub watch_sweep: Option<Duration>,
    pub upload_idle: Option<Duration>,
    pub upload_throttle: Option<u64>,
    pub job_item_delay: Option<Duration>,
    pub transfer_item_delay: Option<Duration>,
    pub quota_idle: Option<Duration>,
    pub quota_script: Option<PathBuf>,
    #[cfg(feature = "test-hooks")]
    pub quota_starts: Option<hub_core::server::ReadStarts>,
    pub sign_in_limit: Option<Duration>,
    pub sign_in_keep: Option<Duration>,
    pub tool_wait: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub plugin_drivers: Option<hub_core::server::PluginDrivers>,
    pub plugin_job_limit: Option<Duration>,
    pub plugin_settle_limit: Option<Duration>,
    pub plugin_sync: Option<Duration>,
    pub plugin_job_keep: Option<Duration>,
    pub plugin_auto: Option<bool>,
    pub picture_save_fail: bool,
    pub lock_idle_secs: Option<i64>,
    pub ssh_config: Option<PathBuf>,
    pub remote_start_wait: Option<Duration>,
    pub relay_grace: Option<Duration>,
    pub relay_pong_timeout: Option<Duration>,
    pub mail_wait: Option<Duration>,
    pub request_wait: Option<Duration>,
    pub version: Option<String>,
    pub install_base: Option<String>,
    pub add_hub_id: Option<String>,
    pub ssh_programs: Option<(PathBuf, PathBuf)>,
    #[cfg(feature = "test-hooks")]
    pub add_hold: Option<Arc<tokio::sync::Semaphore>>,
    #[cfg(feature = "test-hooks")]
    pub carry_on_hold: Option<Arc<tokio::sync::Notify>>,
    pub teams: Option<bool>,
    pub team_waits: Option<hub_teams::Waits>,
    #[cfg(feature = "test-hooks")]
    pub services: Option<Vec<hub_services::Service>>,
    pub updater: Arc<updater::FakeUpdater>,
    pub pty: FakePtyHost,
}

pub fn launch(core: &TestCore, session: &str, cwd: &Path) -> LaunchTicket {
    core.rt.block_on(
        core.agent_mcp()
            .prepare_launch(asker(session, cwd), None, None),
    )
}

impl TestCore {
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
            teams: None,
            team_waits: None,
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
        hooks.teams.teams = self.teams;
        hooks.teams.waits = self.team_waits;
        hooks.transfers.transfer_item_delay = self.transfer_item_delay;
        hooks
    }

    #[cfg(not(feature = "test-hooks"))]
    fn hooks(&self) -> TestHooks {
        TestHooks::default()
    }

    pub fn stop(&mut self) {
        if let Some(server) = self.server.take() {
            self.rt.block_on(server.stop()).unwrap();
        }
    }

    pub fn restart(&mut self) {
        if let Some(server) = self.server.take() {
            self.rt.block_on(server.stop()).unwrap();
        }
        self.serve();
    }

    pub fn restart_on_same_port(&mut self) {
        if let Some(server) = self.server.take() {
            self.rt.block_on(server.stop()).unwrap();
        }
        self.serve_on(self.port);
    }

    pub fn shutdown_sessions(&self) {
        self.rt
            .block_on(self.server.as_ref().unwrap().sessions().shutdown());
    }

    pub fn agent_mcp(&self) -> Arc<hub_core::agent_mcp::AgentMcp> {
        self.server.as_ref().unwrap().agent_mcp()
    }

    pub fn sessions(&self) -> Arc<hub_core::sessions::Sessions> {
        self.server.as_ref().unwrap().sessions()
    }

    pub fn teams(&self) -> hub_teams::TeamsState {
        self.server.as_ref().unwrap().teams()
    }

    pub fn relay(&self) -> hub_core::machines::relay::Relay {
        self.server.as_ref().unwrap().relay()
    }

    pub fn machines(&self) -> Arc<hub_core::machines::Machines> {
        self.server.as_ref().unwrap().machines()
    }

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

    #[cfg(feature = "test-hooks")]
    pub fn relays(&self) -> usize {
        self.server.as_ref().unwrap().relays()
    }

    #[cfg(feature = "test-hooks")]
    pub fn browsers(&self) -> usize {
        self.server.as_ref().unwrap().browsers()
    }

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

    #[cfg(feature = "test-hooks")]
    pub fn notify_stuck_for_test(&self, id: &str) {
        let server = self.server.as_ref().unwrap();
        self.rt.block_on(server.notify_stuck_for_test(id));
    }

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

    #[cfg(feature = "test-hooks")]
    pub fn transfer_parts_kept(&self) -> usize {
        self.server.as_ref().unwrap().transfer_parts_kept()
    }

    #[cfg(feature = "test-hooks")]
    pub fn watched_dirs(&self) -> usize {
        self.server.as_ref().unwrap().watched_dirs()
    }

    pub fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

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

pub fn sha256(text: &str) -> String {
    let hash = Sha256::digest(text.as_bytes());
    hash.iter().map(|b| format!("{b:02x}")).collect()
}
