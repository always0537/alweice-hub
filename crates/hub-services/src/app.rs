use std::sync::Arc;

use hub_base::error::ApiError;
use serde::Serialize;

use crate::errors::SignInError;
use crate::services::{Services, Slot, lock};
use crate::settings::{Known, NotSet};
use crate::store;

const MAX_CLIENT_ID_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceApp {
    pub hint: String,
    pub client_id: Option<String>,
}

pub(crate) fn valid_client_id(text: &str) -> Result<String, ApiError> {
    let id = text.trim();
    let is_valid = (1..=MAX_CLIENT_ID_CHARS).contains(&id.len())
        && id.bytes().all(|byte| byte.is_ascii_graphic());
    is_valid.then(|| id.to_string()).ok_or_else(|| {
        ApiError::bad_request(format!(
            "The Client ID must be 1 to {MAX_CLIENT_ID_CHARS} letters, digits or symbols, without \
             spaces."
        ))
    })
}

impl Slot {
    pub(crate) fn needs_app(&self) -> bool {
        self.service.app_hint.is_some()
    }

    pub(crate) fn own_client_id(&self) -> Result<Option<String>, SignInError> {
        if !self.needs_app() {
            return Ok(None);
        }
        let entered = lock(&self.known).app_client_id.clone();
        entered.map(Some).ok_or(SignInError::NoClientId)
    }

    pub(crate) fn app(&self, known: &Known) -> Option<ServiceApp> {
        self.service.app_hint.clone().map(|hint| ServiceApp {
            hint,
            client_id: known.app_client_id.clone(),
        })
    }
}

impl Services {
    pub(crate) async fn set_app(&self, slot: &Arc<Slot>, client_id: String) -> Result<(), NotSet> {
        let (services, slot) = (self.clone(), slot.clone());
        let done = self.0.db.call(move |c| {
            {
                let known = lock(&slot.known);
                if known.is_connected() {
                    return Ok(Err(NotSet::Connected));
                }
                if known.app_client_id.as_ref() == Some(&client_id) {
                    return Ok(Ok(()));
                }
            }
            store::save_app(c, &slot.service.id, &client_id)?;
            lock(&slot.known).app_client_id = Some(client_id);
            services.tell();
            Ok(Ok(()))
        });
        done.await.unwrap_or_else(|e| Err(NotSet::Database(e)))
    }
}
