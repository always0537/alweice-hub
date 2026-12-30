use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::future::BoxFuture;
use rusqlite::Connection;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;

use super::{Client, START, askpass_exe, bind, events};
use crate::bus::Bus;
use crate::clock::ManualClock;
use crate::config::ProxyOrigin;
use crate::log::Log;
use crate::paths::PathRules;
use crate::stop::StopRequest;
use crate::store::{Migration, open_partial};
use crate::web::layers;
use crate::{AuthState, BaseHooks, CoreConfig, Db, Part, PartEnv, auth, lock};

const STOP_GRACE: Duration = Duration::from_secs(2);

type Build<S, H> =
    Box<dyn Fn(&PartEnv, H) -> BoxFuture<'static, Result<Part<S>, String>> + Send + Sync>;

pub struct PartCore<S, H> {
    pub rt: tokio::runtime::Runtime,
    pub dir: tempfile::TempDir,
    pub clock: Arc<ManualClock>,
    pub port: u16,
    client: Client,
    pub no_home: bool,
    pub proxy_origins: Vec<ProxyOrigin>,
    rules: PathRules,
    migrations: Vec<Migration>,
    base_hooks: BaseHooks,
    hooks: H,
    build: Build<S, H>,
    own_events: bool,
    running: Option<Running<S>>,
}

struct Running<S> {
    state: S,
    stop_part: Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>,
    closing: watch::Sender<bool>,
    stop_server: oneshot::Sender<()>,
    stop_requested: watch::Receiver<Option<StopRequest>>,
    server: JoinHandle<std::io::Result<()>>,
}

impl<S, H> PartCore<S, H>
where
    S: Send + Sync,
    H: Clone + Default,
{
    pub fn start(
        rules: PathRules,
        migrations: Vec<Migration>,
        hooks: H,
        build: impl Fn(&PartEnv, H) -> BoxFuture<'static, Result<Part<S>, String>>
        + Send
        + Sync
        + 'static,
    ) -> PartCore<S, H> {
        PartCore::start_new(rules, migrations, hooks, Box::new(build), false)
    }

    pub fn start_with_own_events(
        rules: PathRules,
        migrations: Vec<Migration>,
        hooks: H,
        build: impl Fn(&PartEnv, H) -> BoxFuture<'static, Result<Part<S>, String>>
        + Send
        + Sync
        + 'static,
    ) -> PartCore<S, H> {
        PartCore::start_new(rules, migrations, hooks, Box::new(build), true)
    }

    fn start_new(
        rules: PathRules,
        migrations: Vec<Migration>,
        hooks: H,
        build: Build<S, H>,
        own_events: bool,
    ) -> PartCore<S, H> {
        let dir = tempfile::tempdir().unwrap();
        for sub in ["data", "home", "bin"] {
            std::fs::create_dir(dir.path().join(sub)).unwrap();
        }
        let mut core = PartCore {
            rt: tokio::runtime::Runtime::new().unwrap(),
            dir,
            clock: Arc::new(ManualClock::new(START)),
            port: 0,
            client: Client {
                port: 0,
                token: "test-token-0123456789".to_string(),
            },
            no_home: false,
            proxy_origins: Vec::new(),
            rules,
            migrations,
            base_hooks: BaseHooks::default(),
            hooks,
            build,
            own_events,
            running: None,
        };
        core.serve_on(0);
        core
    }

    fn serve_on(&mut self, port: u16) {
        let db = Db::new(self.db());
        let listener = self.rt.block_on(bind(port));
        self.port = listener.local_addr().unwrap().port();
        self.client.port = self.port;

        let config = CoreConfig {
            home: (!self.no_home).then(|| self.home()),
            data_dir: self.data_dir(),
            clock: self.clock.clone(),
            token: self.token.clone(),
            proxy_origins: self.proxy_origins.clone(),
            askpass_exe: askpass_exe(),
            computer_name: "TEST-PC".to_string(),
            search_path: Some(self.bin().into_os_string()),
        };
        let log = Log::new(&self.data_dir());
        let bus = Bus::new();
        if let Some(capacity) = self.base_hooks.events_capacity() {
            bus.set_capacity(capacity);
        }
        let (closing, closing_rx) = watch::channel(false);
        let (stop_requested, stop_requested_rx) = watch::channel(None);
        let auth = AuthState::new(
            self.port,
            config.clone(),
            db.clone(),
            log.clone(),
            self.base_hooks.clone(),
        );
        let env = PartEnv {
            config,
            db,
            clock: self.clock.clone(),
            log,
            bus: Arc::new(bus),
            closing: closing_rx,
            stop_requested: Arc::new(stop_requested),
            auth: auth.clone(),
            hooks: self.base_hooks.clone(),
        };

        let made = self
            .rt
            .block_on(async { (self.build)(&env, self.hooks.clone()).await });
        let part = made.unwrap_or_else(|e| panic!("{e}"));
        let mut routes = part.router;
        if !self.own_events {
            routes = routes.merge(events::routes(&env));
        }
        let routes = routes
            .merge(auth::routes(auth.clone()))
            .merge(lock::routes(auth.clone()));
        let hang = self.base_hooks.hang();
        let app = layers(routes, auth, self.rules.clone(), hang, None);
        let (stop_server, stopped) = oneshot::channel::<()>();
        let server = self.rt.spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = stopped.await;
                })
                .await
        });
        self.running = Some(Running {
            state: part.state,
            stop_part: Mutex::new(part.stop),
            closing,
            stop_server,
            stop_requested: stop_requested_rx,
            server,
        });
    }

    pub fn restart(&mut self) {
        self.stop();
        self.serve_on(0);
    }

    pub fn restart_on_same_port(&mut self) {
        self.stop();
        self.serve_on(self.port);
    }
}

impl<S, H> PartCore<S, H> {
    pub fn stop(&mut self) {
        self.end().unwrap();
    }

    fn end(&mut self) -> std::io::Result<()> {
        let Some(running) = self.running.take() else {
            return Ok(());
        };
        running.closing.send_replace(true);
        let _ = running.stop_server.send(());
        let mut server = running.server;
        let stop_part = running
            .stop_part
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        self.rt.block_on(async {
            let served = tokio::time::timeout(STOP_GRACE, &mut server).await;
            if served.is_err() {
                server.abort();
            }
            stop_part().await;
            match served {
                Ok(Ok(result)) => result,
                Ok(Err(e)) => Err(std::io::Error::other(e)),
                Err(_) => Ok(()),
            }
        })
    }

    pub fn state(&self) -> &S {
        &self.running.as_ref().expect("the core is stopped").state
    }

    pub fn stop_requested(&self) -> Option<StopRequest> {
        let running = self.running.as_ref().expect("the core is stopped");
        *running.stop_requested.borrow()
    }

    pub fn base_hooks_mut(&mut self) -> &mut BaseHooks {
        &mut self.base_hooks
    }

    pub fn hooks_mut(&mut self) -> &mut H {
        &mut self.hooks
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

    pub fn db(&self) -> Connection {
        open_partial(&self.data_dir(), &self.migrations).unwrap_or_else(|e| panic!("{e}"))
    }

    pub fn set_password(&self, password: &str) {
        auth::set_password(&mut self.db(), password).unwrap();
    }
}

impl<S, H> Deref for PartCore<S, H> {
    type Target = Client;

    fn deref(&self) -> &Client {
        &self.client
    }
}

impl<S, H> DerefMut for PartCore<S, H> {
    fn deref_mut(&mut self) -> &mut Client {
        &mut self.client
    }
}

impl<S, H> Drop for PartCore<S, H> {
    fn drop(&mut self) {
        let _ = self.end();
    }
}
