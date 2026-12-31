use std::sync::Arc;

use axum::Router;
use futures_util::future::BoxFuture;
use tokio::sync::watch;

use crate::bus::Bus;
use crate::clock::Clock;
use crate::log::Log;
use crate::stop::StopRequest;
use crate::{AuthState, BaseHooks, CoreConfig, Db};

#[derive(Clone)]
pub struct PartEnv {
    pub config: CoreConfig,
    pub db: Db,
    pub clock: Arc<dyn Clock>,
    pub log: Log,
    pub bus: Arc<Bus>,
    pub closing: watch::Receiver<bool>,
    pub stop_requested: Arc<watch::Sender<Option<StopRequest>>>,
    pub auth: AuthState,
    pub hooks: BaseHooks,
}

pub struct Part<S> {
    pub router: Router,
    pub state: S,
    pub stop: Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>,
}
