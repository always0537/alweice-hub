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

pub(crate) const PLUGINS_NOTICE: &str = "plugins.notice";

#[derive(Debug)]
pub(crate) enum FromRemote {
    Session(RemoteNotice),
    Plugins { machine: MachineId, data: Value },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteNotice {
    pub machine: MachineId,
    pub session: String,
    pub kind: NoticeKind,
    pub title: String,
}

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

/// The error is for the log, without what was said: that is the remote's text.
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

pub(crate) struct Inputs {
    pub remote: UnboundedReceiver<FromRemote>,
    pub plugins: UnboundedReceiver<Value>,
    pub machines: Machines,
    pub bus: Weak<Bus>,
}

pub(crate) fn spawn(
    notes: &Arc<dyn SessionNotes>,
    push: Arc<Push>,
    notices: UnboundedReceiver<Notice>,
    inputs: Inputs,
) {
    let stopping = notes.stopping();
    tokio::spawn(run(Arc::downgrade(notes), push, notices, inputs, stopping));
}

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
        tokio::spawn(async move {
            let _ = push.send(&sub, &body, Some(&topic)).await;
        });
    }
}
