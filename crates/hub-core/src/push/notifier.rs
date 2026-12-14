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

use std::sync::{Arc, Weak};

use serde_json::json;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;

use super::{Push, payload};
use crate::relays::{Ready, Relays};
use crate::sessions::{Notice, Sessions};

/// Starts the notifier on the notices `sessions` gives to `notices`; `released` gets what
/// `relays` held once a grace ends with no relay. Its task holds the sessions weakly (they
/// hold the sender: holding them strongly would keep the channel open for ever) and ends when
/// the core stops or the sessions are gone.
pub(crate) fn spawn(
    sessions: &Arc<Sessions>,
    push: Arc<Push>,
    notices: UnboundedReceiver<Notice>,
    relays: Relays,
    released: UnboundedReceiver<Vec<Ready>>,
) {
    let stopping = sessions.stopping();
    tokio::spawn(run(
        Arc::downgrade(sessions),
        push,
        notices,
        relays,
        released,
        stopping,
    ));
}

async fn run(
    sessions: Weak<Sessions>,
    push: Arc<Push>,
    mut notices: UnboundedReceiver<Notice>,
    relays: Relays,
    mut released: UnboundedReceiver<Vec<Ready>>,
    mut stopping: watch::Receiver<bool>,
) {
    loop {
        let notice = tokio::select! {
            notice = notices.recv() => match notice {
                Some(notice) => Ok(notice),
                None => return,
            },
            Some(held) = released.recv() => Err(held),
            // The core stops (or the sessions are gone): nothing more is sent.
            _ = stopping.wait_for(|stopping| *stopping) => return,
        };
        let notice = match notice {
            Ok(notice) => notice,
            Err(held) => {
                for ready in held {
                    send(&push, ready).await;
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
            send(&push, ready).await;
        }
    }
}

/// Pushes `ready` to every live subscription, each on its own task.
async fn send(push: &Arc<Push>, ready: Ready) {
    let subscriptions = match push.live().await {
        Ok(subscriptions) => subscriptions,
        Err(e) => {
            push.log
                .error(&format!("Couldn't read the push subscriptions: {e}"));
            return;
        }
    };
    let Ready { notice, title } = ready;
    let body = Arc::new(payload::notice(notice.kind, &notice.session, &title));
    let topic = Arc::new(payload::topic(&notice.session));
    for sub in subscriptions {
        let (push, body, topic) = (push.clone(), body.clone(), topic.clone());
        // Not waited for: `send` has logged and marked what needs it.
        tokio::spawn(async move {
            let _ = push.send(&sub, &body, Some(&topic)).await;
        });
    }
}
