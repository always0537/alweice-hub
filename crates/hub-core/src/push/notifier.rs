//! The notifier (PRD-25 C2): takes the sessions' notices (needs you, done, failed), reads the
//! session's title as it is then, and sends one encrypted push to every subscription whose
//! sign-in is still valid. Every device gets it (decision 13); each send runs on its own, so a
//! slow push service holds up no other device and no later notice (decision 24). No retry:
//! `Push::send` logs what did not get through and marks a gone subscription.
//!
//! Before pushing, each notice also goes on the bus as a `session.notice` event with the title
//! read for it (DESIGN-34 I1): a Hub that relays this core gets it there and pushes it itself.
//! So while one does, this core does not push it; in the grace after the last relay ended it
//! is held, and pushed with the title read then if no relay comes back (see `relays`).
//!
//! It also pushes the notices of the remote machines' sessions that their relays take in
//! (DESIGN-34 I3), with the machine's id and its name as it is then. Those come with the title
//! the remote read, are not this core's to put on its bus, and are not held for a relay of
//! this core: that only stands in for this core's own sessions.
//!
//! A task of its own pushes the transfers' ends and stuck waits (PRD-39 I13) the same way.

use std::sync::{Arc, Weak};

use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::{broadcast, watch};

use super::{Push, payload};
use crate::machines::datalink::LOCAL;
use crate::machines::{MachineId, MachineView, Machines};
use crate::relays::{Ready, Relays};
use crate::sessions::{Notice, NoticeKind, Sessions};
use crate::transfers::queue::TransferNotice;
use crate::transfers::run::EndState;

#[cfg(test)]
mod tests;

/// A notice about a session of a remote machine, as its relay took it in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteNotice {
    pub machine: MachineId,
    pub session: String,
    pub kind: NoticeKind,
    /// The remote's; `""` for none.
    pub title: String,
}

/// What goes out for `notice`: the body and the `Topic`, naming the machine as `machines` (the
/// list as it is now) does. `None` when the machine is no longer on it: nothing is sent.
pub(crate) fn remote_push(
    notice: &RemoteNotice,
    machines: &[MachineView],
) -> Option<(Vec<u8>, String)> {
    let machine = machines.iter().find(|m| m.id == notice.machine)?;
    let body = payload::remote_notice(
        notice.kind,
        &notice.session,
        &notice.title,
        &machine.id,
        &machine.name,
    );
    Some((body, payload::remote_topic(&machine.id, &notice.session)))
}

/// The name `notice`s push gives machine `id`: `Some(None)` for this machine, `None` when it
/// is no longer on `machines`.
fn machine_name(id: &str, machines: &[MachineView]) -> Option<Option<String>> {
    if id == LOCAL {
        return Some(None);
    }
    machines
        .iter()
        .find(|m| m.id == id)
        .map(|m| Some(m.name.clone()))
}

/// What goes out for a transfer's end or stuck wait (PRD-39 I13): the body and the `Topic`,
/// naming the machines as `machines` (the list as it is now) does. `None`, so nothing is sent,
/// for a transfer cancelled (decision 11: whoever cancelled it knows), a machine no longer on
/// the list, or a wait that does not say which machine and why.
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

/// Starts the task that pushes the transfers' ends and stuck waits from `notices`, which the
/// caller took before any transfer could end. It ends when the core stops (`closing`) or the
/// queue is gone.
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
                // Fallen behind: the ones missed are not pushed, the next ones are.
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

/// What the notifier takes in besides the sessions' notices.
pub(crate) struct Inputs {
    /// What `relays` held, once a grace ends with no relay.
    pub released: UnboundedReceiver<Vec<Ready>>,
    /// The remote machines' notices.
    pub remote: UnboundedReceiver<RemoteNotice>,
    /// Whose names the remote notices give.
    pub machines: Machines,
}

/// Starts the notifier on the notices `sessions` gives to `notices`. Its task holds the
/// sessions weakly (they hold the sender: holding them strongly would keep the channel open
/// for ever) and ends when the core stops or the sessions are gone.
pub(crate) fn spawn(
    sessions: &Arc<Sessions>,
    push: Arc<Push>,
    notices: UnboundedReceiver<Notice>,
    relays: Relays,
    inputs: Inputs,
) {
    let stopping = sessions.stopping();
    tokio::spawn(run(
        Arc::downgrade(sessions),
        push,
        notices,
        relays,
        inputs,
        stopping,
    ));
}

/// One thing for the notifier to do.
enum Next {
    Notice(Notice),
    Released(Vec<Ready>),
    Remote(RemoteNotice),
}

async fn run(
    sessions: Weak<Sessions>,
    push: Arc<Push>,
    mut notices: UnboundedReceiver<Notice>,
    relays: Relays,
    inputs: Inputs,
    mut stopping: watch::Receiver<bool>,
) {
    let Inputs {
        mut released,
        mut remote,
        machines,
    } = inputs;
    loop {
        let next = tokio::select! {
            notice = notices.recv() => match notice {
                Some(notice) => Next::Notice(notice),
                None => return,
            },
            Some(held) = released.recv() => Next::Released(held),
            Some(notice) = remote.recv() => Next::Remote(notice),
            // The core stops (or the sessions are gone): nothing more is sent.
            _ = stopping.wait_for(|stopping| *stopping) => return,
        };
        let notice = match next {
            Next::Notice(notice) => notice,
            Next::Released(held) => {
                for ready in held {
                    send_local(&push, ready).await;
                }
                continue;
            }
            Next::Remote(notice) => {
                if let Some((body, topic)) = remote_push(&notice, &machines.list()) {
                    send(&push, body, topic).await;
                }
                continue;
            }
        };
        let Some(live) = sessions.upgrade() else {
            return;
        };
        let title = match live.title_of(&notice.session).await {
            Ok(title) => title.unwrap_or_default(),
            Err(e) => {
                push.log.error(&format!(
                    "Couldn't read the title of session {} for a push: {e}",
                    notice.session
                ));
                String::new()
            }
        };
        let data = json!({
            "kind": notice.kind.as_str(),
            "title": title,
            "owner": notice.owner,
        });
        let publish = || {
            live.publish("session.notice", Some(&notice.session), data);
        };
        let ready = Ready {
            notice: notice.clone(),
            title,
        };
        let ready = relays.publish_then_push_or_hold(publish, ready);
        drop(live);
        if let Some(ready) = ready {
            send_local(&push, ready).await;
        }
    }
}

/// Pushes the notice of one of this core's sessions.
async fn send_local(push: &Arc<Push>, ready: Ready) {
    let Ready { notice, title } = ready;
    let body = payload::notice(notice.kind, &notice.session, &title);
    send(push, body, payload::topic(&notice.session)).await;
}

/// Pushes `body` with `topic` to every live subscription, each on its own task.
async fn send(push: &Arc<Push>, body: Vec<u8>, topic: String) {
    let subscriptions = match push.live().await {
        Ok(subscriptions) => subscriptions,
        Err(e) => {
            push.log
                .error(&format!("Couldn't read the push subscriptions: {e}"));
            return;
        }
    };
    let (body, topic) = (Arc::new(body), Arc::new(topic));
    for sub in subscriptions {
        let (push, body, topic) = (push.clone(), body.clone(), topic.clone());
        // Not waited for: `send` has logged and marked what needs it.
        tokio::spawn(async move {
            let _ = push.send(&sub, &body, Some(&topic)).await;
        });
    }
}
