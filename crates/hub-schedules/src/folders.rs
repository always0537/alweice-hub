use std::time::Duration;

use async_trait::async_trait;
use axum::http::Method;
use hub_live::address::encoded;
use hub_machines::machines::datalink::LOCAL;
use hub_machines::messages::{Asker, Asking, Unasked};
use hub_teams::act::ActError;
use hub_teams::{Machine, offline};
use serde_json::Value;

const FOLDER_WAIT: Duration = Duration::from_secs(20);

#[async_trait]
pub trait FoldersHere: Send + Sync {
    async fn check(&self, folder: &str) -> Result<String, String>;
}

pub(crate) async fn check(
    here: &dyn FoldersHere,
    asker: &Asker,
    machine: &Machine,
    folder: &str,
) -> Result<String, String> {
    if machine.id == LOCAL {
        return here.check(folder).await;
    }
    let asking = Asking {
        session: None,
        launching: None,
        method: Method::GET,
        path: format!("/api/dirs?path={}", encoded(folder)),
        body: None,
    };
    let (status, body) = match asker.ask(&machine.id, asking, FOLDER_WAIT).await {
        Ok(answer) => answer,
        Err(Unasked::Offline) => return Err(offline(machine)),
        Err(Unasked::Unknown) => return Err(ActError::Unknown.to_string()),
    };
    let body: Value = serde_json::from_slice(&body).unwrap_or_default();
    let text = match status.is_success() {
        true => body["path"].as_str(),
        false => body["error"]["message"].as_str(),
    };
    let text = text.ok_or_else(|| format!("{} answered {status}.", machine.name))?;
    if status.is_success() {
        Ok(text.to_string())
    } else {
        Err(text.to_string())
    }
}
