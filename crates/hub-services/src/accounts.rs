use std::sync::Arc;
use std::sync::atomic::Ordering;

use hub_base::error::ApiError;
use rusqlite::Connection;

use crate::service::Service;
use crate::services::{Services, Slot, lock};
use crate::settings::NotSet;
use crate::store;

pub(crate) const FIRST_NAME: &str = "main";

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Account {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) about: String,
    pub(crate) starts_on: bool,
    pub(crate) signed_in_once: bool,
}

pub(crate) fn kept(c: &Connection, services: Vec<Service>) -> rusqlite::Result<Vec<Arc<Slot>>> {
    let mut slots = Vec::new();
    for service in services {
        let mut accounts = store::accounts(c, &service.id)?;
        if accounts.is_empty() {
            accounts.push(store::add_account(c, &service.id, FIRST_NAME, "", true)?);
        }
        for account in accounts {
            let known = store::known(c, account)?;
            slots.push(Arc::new(Slot::new(service.clone(), known)));
        }
    }
    Ok(slots)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedInAccount {
    pub id: String,
    pub name: Option<String>,
    pub number: u64,
}

const MAX_ABOUT_CHARS: usize = 100;
const MAX_NAME_CHARS: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Described {
    pub(crate) name: String,
    pub(crate) about: String,
}

impl Described {
    pub(crate) fn valid(name: &str, about: &str) -> Result<Described, ApiError> {
        if name.trim().is_empty() {
            return Err(ApiError::bad_request("Enter a name."));
        }
        let is_allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
        if name.len() > MAX_NAME_CHARS || !name.chars().all(is_allowed) {
            let message = "Use up to 20 letters, digits, - and _.";
            return Err(ApiError::bad_request(message));
        }
        let ends_a_line = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
        if about.chars().count() > MAX_ABOUT_CHARS || about.contains(ends_a_line) {
            return Err(ApiError::bad_request("Use up to 100 characters."));
        }
        Ok(Described {
            name: name.to_string(),
            about: about.to_string(),
        })
    }
}

fn unless_same_name<T>(written: rusqlite::Result<T>) -> rusqlite::Result<Result<T, NotSet>> {
    match written {
        Ok(written) => Ok(Ok(written)),
        Err(e) if is_same_name(&e) => Ok(Err(NotSet::SameName)),
        Err(e) => Err(e),
    }
}

fn is_same_name(error: &rusqlite::Error) -> bool {
    let code = error.sqlite_error().map(|error| error.extended_code);
    code == Some(rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE)
}

impl Services {
    pub(crate) async fn add_account(
        &self,
        service: &str,
        described: Described,
    ) -> Result<Arc<Slot>, NotSet> {
        let (services, service) = (self.clone(), service.to_string());
        let added = self.0.db.call(move |c| {
            let Some(first) = services.first_slot(&service) else {
                return Ok(Err(NotSet::NoAccount));
            };
            let Described { name, about } = described;
            let tx = c.transaction()?;
            let added = store::add_account(&tx, &service, &name, &about, false);
            let account = match unless_same_name(added)? {
                Ok(account) => account,
                Err(refused) => return Ok(Err(refused)),
            };
            store::copy_settings(&tx, &first.id, &account.id)?;
            let known = store::known(&tx, account)?;
            tx.commit()?;
            let slot = Arc::new(Slot::new(first.service.clone(), known));
            {
                let mut slots = lock(&services.0.slots);
                let last = slots.iter().rposition(|slot| slot.service.id == service);
                let after_the_last = last.map_or(slots.len(), |at| at + 1);
                slots.insert(after_the_last, slot.clone());
            }
            services.note_change();
            services.tell();
            Ok(Ok(slot))
        });
        added.await.unwrap_or_else(|e| Err(NotSet::Database(e)))
    }

    pub(crate) async fn describe_account(
        &self,
        slot: &Arc<Slot>,
        described: Described,
    ) -> Result<(), NotSet> {
        let (services, of) = (self.clone(), slot.clone());
        let written = self.write(slot, move |c| {
            let Described { name, about } = described;
            {
                let account = &lock(&of.known).account;
                if (&account.name, &account.about) == (&name, &about) {
                    return Ok(Ok(()));
                }
            }
            let written = store::describe_account(c, &of.id, &name, &about);
            if let Err(refused) = unless_same_name(written)? {
                return Ok(Err(refused));
            }
            {
                let account = &mut lock(&of.known).account;
                (account.name, account.about) = (name, about);
            }
            services.note_change();
            services.tell();
            Ok(Ok(()))
        });
        written.await
    }

    pub(crate) async fn remove_account(&self, slot: &Arc<Slot>) -> Result<(), NotSet> {
        if lock(&slot.known).is_connected() {
            return Err(NotSet::Connected);
        }
        let (services, slot) = (self.clone(), slot.clone());
        let remove = async move {
            let _turn = slot.turn.lock().await;
            services.remove_signed_out(&slot).await
        };
        let removed = self.0.runtime.spawn(remove).await;
        match removed.unwrap_or_else(|e| Err(NotSet::Database(e.to_string()))) {
            Err(NotSet::NoAccount) => Ok(()),
            removed => removed,
        }
    }

    async fn remove_signed_out(&self, slot: &Arc<Slot>) -> Result<(), NotSet> {
        let (services, of) = (self.clone(), slot.clone());
        let removed = self.write(slot, move |c| {
            let was_signed_in = {
                let known = lock(&of.known);
                if known.is_connected() {
                    return Ok(Err(NotSet::Connected));
                }
                known.account.signed_in_once
            };
            let service = &of.service.id;
            let tx = c.transaction()?;
            if store::accounts(&tx, service)?.len() == 1 {
                return Ok(Err(NotSet::LastAccount));
            }
            store::remove_account(&tx, &of.id)?;
            let left = store::accounts(&tx, service)?;
            let heir = left.into_iter().next().filter(|_| was_signed_in);
            if let Some(heir) = &heir {
                store::note_signed_in_once(&tx, &heir.id)?;
            }
            tx.commit()?;
            of.removed.store(true, Ordering::SeqCst);
            lock(&of.known).sign_in = None;
            lock(&services.0.slots).retain(|slot| slot.id != of.id);
            if let Some(heir) = heir.and_then(|heir| services.slot(&heir.id)) {
                lock(&heir.known).account.signed_in_once = true;
            }
            services.note_change();
            services.tell();
            Ok(Ok(()))
        });
        removed.await
    }

    pub(crate) async fn write(
        &self,
        slot: &Arc<Slot>,
        write: impl FnOnce(&mut Connection) -> rusqlite::Result<Result<(), NotSet>> + Send + 'static,
    ) -> Result<(), NotSet> {
        let slot = slot.clone();
        let written = self.0.db.call(move |c| {
            if slot.is_removed() {
                return Ok(Err(NotSet::NoAccount));
            }
            write(c)
        });
        written.await.unwrap_or_else(|e| Err(NotSet::Database(e)))
    }

    pub(crate) fn slot(&self, account: &str) -> Option<Arc<Slot>> {
        self.slots().into_iter().find(|slot| slot.id == account)
    }

    pub fn sign_ins(&self, service: &str) -> Vec<SignedInAccount> {
        let mut slots = self.slots();
        slots.retain(|slot| slot.service.id == service);
        let has_several = slots.len() > 1;
        let signed_in = |slot: &Arc<Slot>| {
            let permit = self.permit(slot).ok()?;
            Some(SignedInAccount {
                id: slot.id.clone(),
                name: has_several.then(|| lock(&slot.known).account.name.clone()),
                number: permit.sign_in,
            })
        };
        slots.iter().filter_map(signed_in).collect()
    }

    pub(crate) fn slots(&self) -> Vec<Arc<Slot>> {
        lock(&self.0.slots).clone()
    }

    pub(crate) fn first_slots(&self) -> Vec<Arc<Slot>> {
        let mut slots = self.slots();
        slots.dedup_by(|slot, before| slot.service.id == before.service.id);
        slots
    }

    pub(crate) fn first_slot(&self, service: &str) -> Option<Arc<Slot>> {
        let mut slots = self.slots().into_iter();
        slots.find(|slot| slot.service.id == service)
    }

    pub fn first_account(&self, service: &str) -> Option<String> {
        self.first_slot(service).map(|slot| slot.id.clone())
    }
}

#[cfg(test)]
mod tests;
