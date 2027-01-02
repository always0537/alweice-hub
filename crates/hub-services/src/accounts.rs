use std::sync::Arc;

use rusqlite::Connection;

use crate::service::Service;
use crate::services::{Services, Slot, lock};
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

impl Services {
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
