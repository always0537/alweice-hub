use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hub_base::clock::Clock;
use hub_base::error::{ApiError, internal};
use hub_base::log::Log;
use hub_base::{Db, PartEnv};

use crate::hooks::{Hooks, Limits};
use crate::service::Service;
use crate::sign_in::Attempt;

/// The services and the sign-ins to them. Its clones share one state.
#[derive(Clone)]
pub struct Services(pub(crate) Arc<Inner>);

pub(crate) struct Inner {
    pub(crate) slots: Vec<Arc<Slot>>,
    pub(crate) db: Db,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) log: Log,
    pub(crate) limits: Limits,
}

/// One service and what the Hub knows of it.
pub(crate) struct Slot {
    pub(crate) service: Service,
    /// The user's last press of the button that signs in.
    pub(crate) attempt: Mutex<Attempt>,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Services {
    pub(crate) fn new(env: &PartEnv, hooks: &Hooks) -> Services {
        let slot = |service| {
            Arc::new(Slot {
                service,
                attempt: Mutex::default(),
            })
        };
        Services(Arc::new(Inner {
            slots: hooks.services().into_iter().map(slot).collect(),
            db: env.db.clone(),
            clock: env.clock.clone(),
            log: env.log.clone(),
            limits: hooks.limits(),
        }))
    }

    pub(crate) fn slot(&self, id: &str) -> Option<Arc<Slot>> {
        self.0.slots.iter().find(|s| s.service.id == id).cloned()
    }

    /// Logs why the database did not do what it was asked, and returns the 500 to send.
    pub(crate) fn internal(&self, err: String) -> ApiError {
        internal(&self.0.log, "services", err)
    }
}
