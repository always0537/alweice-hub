use std::time::Duration;

use axum::http::StatusCode;
use hub_machines::machines::{MachineView, Machines, Route};
use hub_machines::messages::{Asker, Asking, Unasked};
use serde_json::Value;

use crate::act::ActError;

pub struct OtherMachine {
    asker: Asker,
    machines: Machines,
    id: String,
}

fn read_answer(status: StatusCode, body: &[u8]) -> Result<Value, ActError> {
    let body: Value = serde_json::from_slice(body).unwrap_or_default();
    if status.is_success() {
        return Ok(body);
    }
    let error = &body["error"];
    Err(match (error["code"].as_str(), error["message"].as_str()) {
        (Some(code), Some(message)) => ActError::refused(code, message),
        _ => ActError::refused(
            "UNEXPECTED_ANSWER",
            format!("The session's machine answered {status}."),
        ),
    })
}

impl OtherMachine {
    pub fn new(asker: Asker, machines: Machines, id: &str) -> OtherMachine {
        OtherMachine {
            asker,
            machines,
            id: id.to_string(),
        }
    }

    fn offline(&self) -> ActError {
        let view = self.machines.get(&self.id);
        ActError::Offline {
            machine: view.map_or_else(|| self.id.clone(), |view| view.name),
        }
    }

    fn in_reach(&self) -> Result<MachineView, ActError> {
        let view = self.machines.get(&self.id);
        match self.machines.route(&self.id) {
            Route::Up { .. } => view.ok_or_else(|| self.offline()),
            Route::Offline | Route::Incompatible => Err(self.offline()),
        }
    }

    pub(crate) async fn read_from(&self, path: &str) -> Result<Value, ActError> {
        self.in_reach()?;
        let text = self.machines.read_from(&self.id, path).await;
        let text = text.ok_or(ActError::Unknown)?;
        serde_json::from_str(&text).map_err(|_| ActError::Unknown)
    }

    pub(crate) async fn ask(&self, asking: Asking, wait: Duration) -> Result<Value, ActError> {
        self.in_reach()?;
        match self.asker.ask(&self.id, asking, wait).await {
            Ok((status, body)) => read_answer(status, &body),
            Err(Unasked::Offline) => Err(self.offline()),
            Err(Unasked::Unknown) => Err(ActError::Unknown),
        }
    }

    pub async fn ask_with(
        &self,
        feature: &str,
        asking: Asking,
        wait: Duration,
    ) -> Result<Value, ActError> {
        let machine = self.in_reach()?;
        if !machine.features.iter().any(|known| known == feature) {
            return Err(ActError::refused(
                "UPDATE_NEEDED",
                format!("Update Alweice Hub on {} first.", machine.name),
            ));
        }
        self.ask(asking, wait).await
    }
}
