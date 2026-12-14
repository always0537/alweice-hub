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

use std::sync::{Arc, Weak};

use serde_json::json;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;

use super::{Push, payload};
use crate::machines::{MachineId, MachineView, Machines};
use crate::relays::{Ready, Relays};
use crate::sessions::{Notice, NoticeKind, Sessions};

#[cfg(test)]
mod tests;

/// A notice about a session of a remote machine, as its relay took it in.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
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
        let data = json!({ "kind": notice.kind.as_str(), "title": title });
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
