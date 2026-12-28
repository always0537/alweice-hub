use std::sync::Arc;

use axum::Router;
use futures_util::future::BoxFuture;
use tokio::sync::watch;

use crate::bus::Bus;
use crate::clock::Clock;
use crate::log::Log;
use crate::{AuthState, BaseHooks, CoreConfig, Db};

/// What each part of the core is made with, the same for all of them.
#[derive(Clone)]
pub struct PartEnv {
    pub config: CoreConfig,
    pub db: Db,
    pub clock: Arc<dyn Clock>,
    pub log: Log,
    pub bus: Arc<Bus>,
    /// Turns true when the server stops.
    pub closing: watch::Receiver<bool>,
    /// Set to true to stop the core as on Ctrl+C.
    pub stop_requested: Arc<watch::Sender<bool>>,
    pub auth: AuthState,
    pub hooks: BaseHooks,
}

/// A part of the core, made and ready to serve.
pub struct Part<S> {
    /// Its routes, with their state.
    pub router: Router,
    pub state: S,
    /// Stops the part's background work and waits for its end; does nothing when it has none. It
    /// does not end live sessions.
    pub stop: Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>,
}
