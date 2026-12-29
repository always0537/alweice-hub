//! The notifier (PRD-25 C2): takes the sessions' notices (needs you, done, failed), reads the
//! session's title as it is then, and sends one encrypted push to every subscription whose
//! sign-in is still valid. Every device gets it (decision 13); each send runs on its own, so a
//! slow push service holds up no other device and no later notice (decision 24). No retry:
//! `Push::send` logs what did not get through and marks a gone subscription.
//!
//! Before pushing, each notice also goes on the bus as a `session.notice` event with the title
//! read for it (DESIGN-34 I1) and whose the session was then. Only the Hub a session belongs to
//! pushes its notices (PRD-57): this core those of its own sessions, whoever relays it; another
//! Hub finds its own on the bus. When that Hub is off or not connected nobody pushes them: no
//! Hub stands in for another.
//!
//! It also pushes the notices of this Hub's sessions on the remote machines, which their relays
//! take in and pick out (DESIGN-34 I3), with the machine's id and its name as it is then. Those
//! come with the title the remote read, and are not this core's to put on its bus.
//!
//! What this Hub has to tell of the plugins that update themselves (PRD-67) also goes on the bus
//! first, as a `plugins.notice` event, and then to every device. The event names the plugins
//! (ADR-67-1), so that a Hub connected to this one can tell its own devices: of such an event of a
//! remote machine this core pushes what it can read, with the machine's name.

use std::sync::{Arc, Weak};

use hub_base::bus::Bus;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;

use super::plugins::PluginNotice;
use super::{Notice, NoticeKind, Push, SessionNotes, payload};
use crate::machines::{MachineId, MachineView, Machines};

#[cfg(test)]
mod tests;

/// The event a Hub gives for each notice of its plugins (DESIGN-67 I4).
pub(crate) const PLUGINS_NOTICE: &str = "plugins.notice";

/// What the relays take in for the notifier.
#[derive(Debug)]
pub(crate) enum FromRemote {
    Session(RemoteNotice),
    /// The `data` of a [`PLUGINS_NOTICE`], not checked yet.
    Plugins {
        machine: MachineId,
        data: Value,
    },
}

/// A notice about a session of this Hub's on a remote machine, as its relay took it in.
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

/// As [`remote_push`], for what the machine with the id `machine` told of its plugins. The error is
/// the line for the log, without what was said: that is the remote's text.
pub(crate) fn remote_plugins_push(
    data: &Value,
    machine: &str,
    machines: &[MachineView],
) -> Result<Option<(Vec<u8>, String)>, String> {
    let Some(machine) = machines.iter().find(|m| m.id == machine) else {
        return Ok(None);
    };
    let notice = PluginNotice::read(data).ok_or_else(|| {
        format!(
            "Dropped a plugin notice from machine {}: it can't be read.",
            machine.id
        )
    })?;
    Ok(Some(notice.push(Some((&machine.id, &machine.name)))))
}

/// What the notifier takes in besides the sessions' notices.
pub(crate) struct Inputs {
    /// The notices of this Hub's sessions on the remote machines, and of those machines' plugins.
    pub remote: UnboundedReceiver<FromRemote>,
    /// What this Hub has to tell of its plugins (DESIGN-67 I3).
    pub plugins: UnboundedReceiver<Value>,
    /// Whose names the remote notices give.
    pub machines: Machines,
    /// Where each notice of this core's sessions and plugins goes as an event.
    pub bus: Weak<Bus>,
}

/// Starts the notifier on the `notices` of the sessions `notes` knows. Its task holds `notes`
/// weakly and ends when the core stops or they are gone.
pub(crate) fn spawn(
    notes: &Arc<dyn SessionNotes>,
    push: Arc<Push>,
    notices: UnboundedReceiver<Notice>,
    inputs: Inputs,
) {
    let stopping = notes.stopping();
    tokio::spawn(run(Arc::downgrade(notes), push, notices, inputs, stopping));
}

/// One thing for the notifier to do.
enum Next {
    Notice(Notice),
    Remote(FromRemote),
    Plugins(Value),
}

async fn run(
    notes: Weak<dyn SessionNotes>,
    push: Arc<Push>,
    mut notices: UnboundedReceiver<Notice>,
    inputs: Inputs,
    mut stopping: watch::Receiver<bool>,
) {
    let Inputs {
        mut remote,
        mut plugins,
        machines,
        bus,
    } = inputs;
    loop {
        let next = tokio::select! {
            notice = notices.recv() => match notice {
                Some(notice) => Next::Notice(notice),
                None => return,
            },
            Some(notice) = remote.recv() => Next::Remote(notice),
            Some(notice) = plugins.recv() => Next::Plugins(notice),
            // The core stops (or the sessions are gone): nothing more is sent.
            _ = stopping.wait_for(|stopping| *stopping) => return,
        };
        let notice = match next {
            Next::Notice(notice) => notice,
            Next::Remote(notice) => {
                let list = machines.list();
                let pushed = match &notice {
                    FromRemote::Session(notice) => Ok(remote_push(notice, &list)),
                    FromRemote::Plugins { machine, data } => {
                        remote_plugins_push(data, machine, &list)
                    }
                };
                match pushed {
                    Ok(Some((body, topic))) => send(&push, body, topic).await,
                    Ok(None) => {}
                    Err(e) => push.log.error(&e),
                }
                continue;
            }
            Next::Plugins(data) => {
                let Some(notice) = PluginNotice::read(&data) else {
                    push.log.error("Dropped a plugin notice: it can't be read.");
                    continue;
                };
                let Some(bus) = bus.upgrade() else {
                    return;
                };
                bus.publish(PLUGINS_NOTICE, None, data);
                drop(bus);
                let (body, topic) = notice.push(None);
                send(&push, body, topic).await;
                continue;
            }
        };
        let (Some(notes), Some(bus)) = (notes.upgrade(), bus.upgrade()) else {
            return;
        };
        let title = match notes.title_of(&notice.session).await {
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
        bus.publish("session.notice", Some(&notice.session), data);
        drop((notes, bus));
        if notice.own {
            let body = payload::notice(notice.kind, &notice.session, &title);
            send(&push, body, payload::topic(&notice.session)).await;
        }
    }
}

/// Pushes `body` with `topic` to every live subscription, each on its own task.
pub async fn send(push: &Arc<Push>, body: Vec<u8>, topic: String) {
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
