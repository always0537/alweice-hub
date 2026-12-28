use std::ops::Deref;
use std::sync::Arc;

use hub_base::bus::Bus;
use hub_base::clock::Clock;
use hub_base::error::{self, ApiError};
use hub_base::log::Log;
use hub_base::{AuthState, BaseHooks, CoreConfig, Db, PartEnv};

use crate::{Deps, Files, Hooks, RemoteFiles};

/// What the routes of this part work with; its clones share everything.
#[derive(Clone)]
pub struct FilesState(Arc<Shared>);

pub struct Shared {
    pub config: CoreConfig,
    pub db: Db,
    pub log: Log,
    pub clock: Arc<dyn Clock>,
    pub auth: AuthState,
    pub base_hooks: BaseHooks,
    pub hooks: Hooks,
    pub bus: Arc<Bus>,
    pub files: Files,
    pub remote: Arc<dyn RemoteFiles>,
}

impl Deref for FilesState {
    type Target = Shared;

    fn deref(&self) -> &Shared {
        &self.0
    }
}

impl FilesState {
    pub(crate) fn new(env: &PartEnv, deps: Deps, hooks: Hooks, files: Files) -> FilesState {
        FilesState(Arc::new(Shared {
            config: env.config.clone(),
            db: env.db.clone(),
            log: env.log.clone(),
            clock: env.clock.clone(),
            auth: env.auth.clone(),
            base_hooks: env.hooks.clone(),
            hooks,
            bus: env.bus.clone(),
            files,
            remote: deps.remote,
        }))
    }

    /// Logs what went wrong and returns the 500 to send. `context` and `err` must not hold
    /// secrets.
    pub(crate) fn internal(&self, context: &str, err: impl std::fmt::Display) -> ApiError {
        error::internal(&self.log, context, err)
    }

    /// How many folders the system watches for the file watches now: folders on Linux,
    /// first-level folders or drive roots on Windows.
    #[cfg(feature = "test-hooks")]
    pub fn watched_dirs(&self) -> usize {
        self.files.watch.watched_dirs()
    }

    /// How many file ids of transfers this core keeps a part's state for.
    #[cfg(feature = "test-hooks")]
    pub fn transfer_parts_kept(&self) -> usize {
        self.files.transfer_parts.kept()
    }
}
