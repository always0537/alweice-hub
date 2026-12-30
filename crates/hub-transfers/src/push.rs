use std::sync::Arc;

use hub_machines::machines::datalink::LOCAL;
use hub_machines::machines::{MachineView, Machines};
use hub_machines::push::notifier::send;
use hub_machines::push::{Push, payload};
use serde_json::{Value, json};
use tokio::sync::{broadcast, watch};

use super::queue::TransferNotice;
use super::run::EndState;

#[cfg(test)]
mod tests;

fn machine_name(id: &str, machines: &[MachineView]) -> Option<Option<String>> {
    if id == LOCAL {
        return Some(None);
    }
    machines
        .iter()
        .find(|m| m.id == id)
        .map(|m| Some(m.name.clone()))
}

pub(crate) fn transfer_push(
    notice: &TransferNotice,
    machines: &[MachineView],
) -> Option<(Vec<u8>, String)> {
    match notice {
        TransferNotice::Ended {
            id,
            name,
            to,
            state,
            failed,
        } => {
            let failed = match state {
                EndState::Partial => Some(*failed),
                EndState::Done | EndState::Failed => None,
                EndState::Cancelled => return None,
            };
            let to = machine_name(to, machines)?;
            let body =
                payload::transfer_notice(state.name(), id, name, to.as_deref(), failed, None);
            Some((body, payload::transfer_topic(id)))
        }
        TransferNotice::Stuck { id, name, to, wait } => {
            let machine = wait.get("machine")?.as_str()?;
            let why = wait.get("why")?.as_str()?;
            let need = wait.get("need").cloned().unwrap_or(Value::Null);
            let machine = machine_name(machine, machines)?;
            let to = machine_name(to, machines)?;
            let wait = json!({ "machine": machine, "why": why, "need": need });
            let body = payload::transfer_notice("stuck", id, name, to.as_deref(), None, Some(wait));
            Some((body, payload::transfer_topic(id)))
        }
    }
}

pub(crate) fn spawn_transfers(
    push: Arc<Push>,
    notices: broadcast::Receiver<TransferNotice>,
    machines: Machines,
    closing: watch::Receiver<bool>,
) {
    tokio::spawn(run_transfers(push, notices, machines, closing));
}

async fn run_transfers(
    push: Arc<Push>,
    mut notices: broadcast::Receiver<TransferNotice>,
    machines: Machines,
    mut closing: watch::Receiver<bool>,
) {
    loop {
        let notice = tokio::select! {
            notice = notices.recv() => match notice {
                Ok(notice) => notice,
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return,
            },
            _ = closing.wait_for(|closing| *closing) => return,
        };
        if let Some((body, topic)) = transfer_push(&notice, &machines.list()) {
            send(&push, body, topic).await;
        }
    }
}
