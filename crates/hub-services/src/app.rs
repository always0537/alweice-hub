use std::sync::Arc;

use hub_base::error::ApiError;
use serde::Serialize;

use crate::errors::SignInError;
use crate::secret::Secret;
use crate::services::{Services, Slot, lock};
use crate::settings::{Known, NotSet};
use crate::store;

const MAX_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceApp {
    pub hint: String,
    pub client_id: Option<String>,
    pub has_secret: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OwnApp {
    pub(crate) client_id: String,
    pub(crate) client_secret: Option<Secret>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct EnteredApp {
    pub(crate) client_id: String,
    pub(crate) client_secret: Option<Secret>,
}

pub(crate) fn valid_client_id(text: &str) -> Result<String, ApiError> {
    valid("Client ID", text)
}

pub(crate) fn valid_client_secret(text: &str) -> Result<Secret, ApiError> {
    valid("client secret", text).map(Secret)
}

fn valid(what: &str, text: &str) -> Result<String, ApiError> {
    let text = text.trim();
    let is_valid =
        (1..=MAX_CHARS).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_graphic());
    is_valid.then(|| text.to_string()).ok_or_else(|| {
        ApiError::bad_request(format!(
            "The {what} must be 1 to {MAX_CHARS} letters, digits or symbols, without spaces."
        ))
    })
}

impl EnteredApp {
    fn completed(self, kept: Option<&OwnApp>, needs_secret: bool) -> Result<OwnApp, NotSet> {
        let EnteredApp {
            client_id,
            client_secret,
        } = self;
        let kept_secret = || {
            let kept = kept.filter(|kept| kept.client_id == client_id)?;
            kept.client_secret.clone()
        };
        let client_secret = client_secret.or_else(kept_secret);
        if needs_secret && client_secret.is_none() {
            return Err(NotSet::NoClientSecret);
        }
        Ok(OwnApp {
            client_id,
            client_secret,
        })
    }
}

impl Slot {
    pub(crate) fn needs_app(&self) -> bool {
        self.service.app_hint.is_some()
    }

    pub(crate) fn needs_app_secret(&self) -> bool {
        self.needs_app() && self.service.app_secret
    }

    pub(crate) fn own_app(&self) -> Result<Option<OwnApp>, SignInError> {
        if !self.needs_app() {
            return Ok(None);
        }
        let entered = lock(&self.known).app.clone();
        if !self.needs_app_secret() {
            let entered = entered.ok_or(SignInError::NoClientId)?;
            return Ok(Some(OwnApp {
                client_secret: None,
                ..entered
            }));
        }
        entered
            .filter(|app| app.client_secret.is_some())
            .map(Some)
            .ok_or(SignInError::NoClientIdAndSecret)
    }

    pub(crate) fn app_secret(&self) -> Option<Secret> {
        self.own_app().ok()??.client_secret
    }

    pub(crate) fn app(&self, known: &Known) -> Option<ServiceApp> {
        let hint = self.service.app_hint.clone()?;
        let entered = known.app.as_ref();
        let has_secret = entered.is_some_and(|app| app.client_secret.is_some());
        Some(ServiceApp {
            hint,
            client_id: entered.map(|app| app.client_id.clone()),
            has_secret: self.needs_app_secret().then_some(has_secret),
        })
    }
}

impl Services {
    pub(crate) async fn set_app(
        &self,
        slot: &Arc<Slot>,
        entered: EnteredApp,
    ) -> Result<(), NotSet> {
        let (services, slot) = (self.clone(), slot.clone());
        let done = self.0.db.call(move |c| {
            let app = {
                let known = lock(&slot.known);
                if known.is_connected() {
                    return Ok(Err(NotSet::Connected));
                }
                let kept = known.app.as_ref();
                let app = match entered.completed(kept, slot.needs_app_secret()) {
                    Ok(app) => app,
                    Err(refused) => return Ok(Err(refused)),
                };
                if kept == Some(&app) {
                    return Ok(Ok(()));
                }
                app
            };
            store::save_app(c, &slot.service.id, &app)?;
            lock(&slot.known).app = Some(app);
            services.tell();
            Ok(Ok(()))
        });
        done.await.unwrap_or_else(|e| Err(NotSet::Database(e)))
    }
}

#[cfg(test)]
mod tests;
