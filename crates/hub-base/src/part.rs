use std::sync::Arc;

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
