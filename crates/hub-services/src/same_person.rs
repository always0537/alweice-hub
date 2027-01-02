use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::app::OwnApp;
use crate::errors::SignInError;
use crate::service::Service;
use crate::services::{Services, Slot, lock};
use crate::store::SignIn;

#[derive(Debug, PartialEq)]
struct Person {
    identity: String,
    sites: BTreeSet<String>,
}

impl Person {
    fn of(service: &Service, sign_in: SignIn) -> Option<Person> {
        let sites = match &service.sites {
            Some(_) => sign_in.sites?.into_iter().collect(),
            None => BTreeSet::new(),
        };
        Some(Person {
            identity: sign_in.identity?,
            sites,
        })
    }
}

impl Slot {
    async fn last_sign_in(&self) -> Option<SignIn> {
        let _renewed = self.turn.lock().await;
        self.leaving.fetch_add(1, Ordering::SeqCst);
        self.sign_in()
    }
}

impl Services {
    pub(crate) fn check_of(&self, service: &str) -> Arc<Mutex<()>> {
        let mut checks = lock(&self.0.checks);
        checks.entry(service.to_string()).or_default().clone()
    }

    pub(crate) async fn of_another_person(
        &self,
        slot: &Arc<Slot>,
        app: OwnApp,
        new: SignIn,
        deadline: Instant,
    ) -> Result<SignIn, SignInError> {
        let service = &slot.service;
        let mut others = self.slots();
        others.retain(|other| {
            other.service.id == service.id && other.id != slot.id && other.sign_in().is_some()
        });
        if service.identity.is_none() || others.is_empty() {
            return Ok(new);
        }
        let new = self.looked_at(slot, app, new, deadline).await;
        let Some(person) = Person::of(service, new.clone()) else {
            return Ok(new);
        };
        for other in others {
            if self.person_of(&other, deadline).await.as_ref() == Some(&person) {
                let name = lock(&other.known).account.name.clone();
                return Err(SignInError::SamePerson(name));
            }
        }
        Ok(new)
    }

    async fn looked_at(&self, slot: &Slot, app: OwnApp, new: SignIn, deadline: Instant) -> SignIn {
        let draft = Arc::new(Slot::draft(slot, app, new.clone()));
        let shown = self.look(&draft, &new, deadline).await;
        let newest = draft.last_sign_in().await;
        shown.added_to(newest.unwrap_or(new))
    }

    async fn person_of(&self, slot: &Arc<Slot>, deadline: Instant) -> Option<Person> {
        let sign_in = slot.sign_in()?;
        let known = Person::of(&slot.service, sign_in.clone());
        if known.is_some() || sign_in.access_token.is_none() {
            return known;
        }
        let shown = self.look(slot, &sign_in, deadline).await;
        Person::of(&slot.service, shown.added_to(sign_in))
    }
}
