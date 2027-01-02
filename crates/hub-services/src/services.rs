use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use hub_base::bus::Bus;
use hub_base::clock::Clock;
use hub_base::error::{ApiError, internal};
use hub_base::log::Log;
use hub_base::{Db, PartEnv};
use rusqlite::Connection as Database;
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::accounts;
use crate::app::OwnApp;
use crate::client::Connection;
use crate::hooks::{Hooks, Limits};
use crate::lists::Reading;
use crate::oauth::Metadata;
use crate::renewal::{Exchanges, Renewals};
use crate::service::Service;
use crate::settings::Known;
use crate::sign_in::Attempt;
use crate::store::{self, SignIn};

#[derive(Clone)]
pub struct Services(pub(crate) Arc<Inner>);

pub(crate) struct Inner {
    pub(crate) slots: Mutex<Vec<Arc<Slot>>>,
    pub(crate) db: Db,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) log: Log,
    pub(crate) limits: Limits,
    pub(crate) bus: Weak<Bus>,
    pub(crate) runtime: Handle,
    pub(crate) exchanges: watch::Sender<Exchanges>,
    pub(crate) changes: watch::Sender<u64>,
    pub(crate) checks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

pub(crate) struct Slot {
    pub(crate) id: String,
    is_draft: bool,
    pub(crate) service: Service,
    pub(crate) attempt: Mutex<Attempt>,
    pub(crate) turn: Arc<tokio::sync::Mutex<()>>,
    pub(crate) known: Mutex<Known>,
    numbers: AtomicU64,
    pub(crate) leaving: AtomicUsize,
    pub(crate) removed: AtomicBool,
    pub(crate) metadata: Mutex<Option<Metadata>>,
    pub(crate) connection: tokio::sync::Mutex<Option<Connection>>,
    pub(crate) renewals: Mutex<Renewals>,
    pub(crate) reading: Mutex<Reading>,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Slot {
    pub(crate) fn new(service: Service, known: Known) -> Slot {
        Slot {
            id: known.account.id.clone(),
            is_draft: false,
            service,
            attempt: Mutex::default(),
            turn: Arc::default(),
            known: Mutex::new(known),
            numbers: AtomicU64::new(0),
            leaving: AtomicUsize::new(0),
            removed: AtomicBool::new(false),
            metadata: Mutex::default(),
            connection: tokio::sync::Mutex::default(),
            renewals: Mutex::default(),
            reading: Mutex::default(),
        }
    }

    pub(crate) fn draft(of: &Slot, app: OwnApp, sign_in: SignIn) -> Slot {
        let known = Known {
            app: Some(app),
            sign_in: Some(sign_in),
            ..Known::default()
        };
        Slot {
            is_draft: true,
            metadata: Mutex::new(lock(&of.metadata).clone()),
            ..Slot::new(of.service.clone(), known)
        }
    }

    pub(crate) fn next_number(&self) -> u64 {
        self.numbers.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub(crate) fn is_removed(&self) -> bool {
        self.removed.load(Ordering::SeqCst)
    }

    pub(crate) fn sign_in(&self) -> Option<SignIn> {
        lock(&self.known).sign_in.clone()
    }
}

impl Services {
    pub(crate) async fn start(env: &PartEnv, hooks: &Hooks) -> Result<Services, String> {
        let services = hooks.services();
        let slots = env.db.call(move |c| {
            let tx = c.transaction()?;
            let slots = accounts::kept(&tx, services)?;
            tx.commit()?;
            Ok(slots)
        });
        Ok(Services(Arc::new(Inner {
            slots: Mutex::new(slots.await?),
            db: env.db.clone(),
            clock: env.clock.clone(),
            log: env.log.clone(),
            limits: hooks.limits(),
            bus: Arc::downgrade(&env.bus),
            runtime: Handle::current(),
            exchanges: watch::Sender::default(),
            changes: watch::Sender::default(),
            checks: Mutex::default(),
        })))
    }

    pub(crate) async fn change(
        &self,
        slot: &Arc<Slot>,
        change: impl FnOnce(&Database, Option<SignIn>) -> rusqlite::Result<Option<SignIn>>
        + Send
        + 'static,
    ) -> Result<(), String> {
        let (services, slot) = (self.clone(), slot.clone());
        let changed = self.0.db.call(move |c| {
            if slot.is_removed() {
                return Ok(());
            }
            let id = &slot.id;
            let before = slot.sign_in();
            if slot.is_draft {
                let after = change(c, before)?;
                lock(&slot.known).sign_in = after;
                return Ok(());
            }
            let tx = c.transaction()?;
            let after = change(&tx, before.clone())?;
            match &after {
                _ if after == before => {}
                Some(sign_in) => store::save_sign_in(&tx, id, sign_in)?,
                None => store::remove_sign_in(&tx, id)?,
            }
            let is_first = after.is_some() && !lock(&slot.known).account.signed_in_once;
            if is_first {
                store::note_signed_in_once(&tx, id)?;
            }
            let number = |sign_in: &Option<SignIn>| sign_in.as_ref().map(|s| s.number);
            let is_another = after.is_none() || number(&after) != number(&before);
            if is_another {
                store::clear_allowed(&tx, id)?;
            }
            tx.commit()?;
            let works = |sign_in: &Option<SignIn>| {
                let sign_in = sign_in.as_ref();
                sign_in.map(|s| (s.number, s.access_token.is_some()))
            };
            let counts = works(&before) != works(&after);
            let told = before.map(shown) != after.clone().map(shown);
            {
                let mut known = lock(&slot.known);
                known.sign_in = after;
                known.account.signed_in_once |= is_first;
                if is_another {
                    known.allowed.clear();
                }
                if counts {
                    services.note_change();
                }
            }
            if told {
                services.tell();
            }
            Ok(())
        });
        changed.await
    }

    pub(crate) fn internal(&self, err: String) -> ApiError {
        internal(&self.0.log, "services", err)
    }
}

fn shown(sign_in: SignIn) -> SignIn {
    SignIn {
        client_id: String::new(),
        access_token: None,
        expires_at: None,
        refresh_token: None,
        renewed_at: None,
        listed_at: None,
        identity: None,
        ..sign_in
    }
}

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
