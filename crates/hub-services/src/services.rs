use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use hub_base::bus::Bus;
use hub_base::clock::Clock;
use hub_base::error::{ApiError, internal};
use hub_base::log::Log;
use hub_base::{Db, PartEnv};
use rusqlite::Connection as Database;
use serde_json::json;
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::client::Connection;
use crate::hooks::{Hooks, Limits};
use crate::lists::Reading;
use crate::oauth::Metadata;
use crate::renewal::{Exchanges, Renewals};
use crate::service::Service;
use crate::sign_in::Attempt;
use crate::store::{self, SignIn};

/// The services and the sign-ins to them. Its clones share one state.
#[derive(Clone)]
pub struct Services(pub(crate) Arc<Inner>);

pub(crate) struct Inner {
    pub(crate) slots: Vec<Arc<Slot>>,
    pub(crate) db: Db,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) log: Log,
    pub(crate) limits: Limits,
    /// Weak: the bus must not outlive the server for this.
    bus: Weak<Bus>,
    pub(crate) runtime: Handle,
    pub(crate) exchanges: watch::Sender<Exchanges>,
}

/// One service and what the Hub knows of it.
pub(crate) struct Slot {
    pub(crate) service: Service,
    /// The user's last press of the button that signs in.
    pub(crate) attempt: Mutex<Attempt>,
    /// Held while tokens are asked for and kept, and while they are given up: one at a time.
    pub(crate) turn: Arc<tokio::sync::Mutex<()>>,
    /// The same as in the database; only [`Services::change`] changes either.
    sign_in: Mutex<Option<SignIn>>,
    /// The last number given; see [`Slot::next_number`].
    numbers: AtomicU64,
    /// How many requests to sign out are under way: nothing new is done with the sign-in then.
    pub(crate) leaving: AtomicUsize,
    /// What the service last said of signing in.
    pub(crate) metadata: Mutex<Option<Metadata>>,
    pub(crate) connection: tokio::sync::Mutex<Option<Connection>>,
    pub(crate) renewals: Mutex<Renewals>,
    pub(crate) reading: Mutex<Reading>,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Slot {
    fn new(service: Service, sign_in: Option<SignIn>) -> Slot {
        Slot {
            service,
            attempt: Mutex::default(),
            turn: Arc::default(),
            sign_in: Mutex::new(sign_in),
            numbers: AtomicU64::new(0),
            leaving: AtomicUsize::new(0),
            metadata: Mutex::default(),
            connection: tokio::sync::Mutex::default(),
            renewals: Mutex::default(),
            reading: Mutex::default(),
        }
    }

    /// Another each time in this run of the Hub: for sign-ins, connections and requests. The one kept
    /// from an earlier run has 0.
    pub(crate) fn next_number(&self) -> u64 {
        self.numbers.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub(crate) fn sign_in(&self) -> Option<SignIn> {
        lock(&self.sign_in).clone()
    }
}

impl Services {
    /// Reads the sign-ins kept.
    pub(crate) async fn start(env: &PartEnv, hooks: &Hooks) -> Result<Services, String> {
        let services = hooks.services();
        let read = env.db.call(move |c| {
            let slot = |service: Service| {
                let sign_in = store::sign_in(c, &service.id)?;
                Ok(Arc::new(Slot::new(service, sign_in)))
            };
            services.into_iter().map(slot).collect()
        });
        Ok(Services(Arc::new(Inner {
            slots: read.await?,
            db: env.db.clone(),
            clock: env.clock.clone(),
            log: env.log.clone(),
            limits: hooks.limits(),
            bus: Arc::downgrade(&env.bus),
            runtime: Handle::current(),
            exchanges: watch::Sender::default(),
        })))
    }

    pub(crate) fn slot(&self, id: &str) -> Option<Arc<Slot>> {
        self.0.slots.iter().find(|s| s.service.id == id).cloned()
    }

    /// Changes the sign-in to a service to what `change` makes of it, in the database first; it may
    /// change other tables too. Tells the browsers when something they show is another.
    pub(crate) async fn change(
        &self,
        slot: &Arc<Slot>,
        change: impl FnOnce(&Database, Option<SignIn>) -> rusqlite::Result<Option<SignIn>>
        + Send
        + 'static,
    ) -> Result<(), String> {
        let (slot, bus) = (slot.clone(), self.0.bus.clone());
        let changed = self.0.db.call(move |c| {
            let id = &slot.service.id;
            let before = slot.sign_in();
            let tx = c.transaction()?;
            let after = change(&tx, before.clone())?;
            match &after {
                _ if after == before => {}
                Some(sign_in) => store::save_sign_in(&tx, id, sign_in)?,
                None => store::remove_sign_in(&tx, id)?,
            }
            tx.commit()?;
            let told = before.map(shown) != after.clone().map(shown);
            *lock(&slot.sign_in) = after;
            if told && let Some(bus) = bus.upgrade() {
                bus.publish("services.changed", None, json!({}));
            }
            Ok(())
        });
        changed.await
    }

    /// Logs why the database did not do what it was asked, and returns the 500 to send.
    pub(crate) fn internal(&self, err: String) -> ApiError {
        internal(&self.0.log, "services", err)
    }
}

/// `sign_in` with only what the browsers show of it, or would have to ask again for.
fn shown(sign_in: SignIn) -> SignIn {
    SignIn {
        client_id: String::new(),
        access_token: None,
        expires_at: None,
        refresh_token: None,
        renewed_at: None,
        listed_at: None,
        ..sign_in
    }
}

/// While it is there, the user is signing out of the service.
pub(crate) struct Leaving(Arc<Slot>);

impl Leaving {
    pub(crate) fn new(slot: &Arc<Slot>) -> Leaving {
        slot.leaving.fetch_add(1, Ordering::SeqCst);
        Leaving(slot.clone())
    }
}

impl Drop for Leaving {
    fn drop(&mut self) {
        self.0.leaving.fetch_sub(1, Ordering::SeqCst);
    }
}
