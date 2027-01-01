use std::sync::{Arc, Weak};

use hub_base::bus::Bus;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;

use super::plugins::PluginNotice;
use super::schedules::ScheduleNotice;
use super::{Notice, NoticeGate, Push, SessionNotes, SessionNotice, payload};
use crate::machines::{MachineId, MachineView, Machines};

#[cfg(test)]
mod tests;

pub(crate) const PLUGINS_NOTICE: &str = "plugins.notice";

#[derive(Debug)]
pub(crate) enum FromRemote {
    Session(SessionNotice),
    Plugins { machine: MachineId, data: Value },
}

pub(crate) fn session_push(
    notice: &SessionNotice,
    machines: &[MachineView],
) -> Option<(Vec<u8>, String)> {
    let SessionNotice {
        machine,
        session,
        title,
        kind,
        quota_until,
        ..
    } = notice;
    let is_for_quota = quota_until.is_some();
    let Some(machine) = machine else {
        let body = payload::notice(*kind, session, title, None, is_for_quota);
        return Some((body, payload::topic(session)));
    };
    let machine = machines.iter().find(|m| m.id == *machine)?;
    let named = payload::Machine {
        id: &machine.id,
        name: &machine.name,
    };
    let body = payload::notice(*kind, session, title, Some(named), is_for_quota);
    Some((body, payload::remote_topic(&machine.id, session)))
}

fn event_data(notice: &Notice, title: &str) -> Value {
    let mut data = json!({
        "kind": notice.kind.as_str(),
        "title": title,
        "owner": notice.owner,
    });
    if notice.by_user {
        data["byUser"] = json!(true);
    }
    if notice.again {
        data["again"] = json!(true);
    }
    if let Some(until) = notice.quota_until {
        data["quotaUntil"] = json!(until);
    }
    data
}

struct OwnNotices {
    push: Arc<Push>,
    machines: Machines,
    gate: Option<Arc<dyn NoticeGate>>,
}

impl OwnNotices {
    async fn send(&self, notice: SessionNotice) {
        let notice = match &self.gate {
            Some(gate) => gate.decide(notice).await,
            None => Some(notice),
        };
        let Some(notice) = notice else {
            return;
        };
        if let Some((body, topic)) = session_push(&notice, &self.machines.list()) {
            send(&self.push, body, topic).await;
        }
    }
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
    pub schedules: UnboundedReceiver<Value>,
    pub on_behalf: UnboundedReceiver<SessionNotice>,
    pub gate: Option<Arc<dyn NoticeGate>>,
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
    Schedule(Value),
    OnBehalf(SessionNotice),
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
        mut schedules,
        mut on_behalf,
        gate,
        machines,
        bus,
    } = inputs;
    let own = OwnNotices {
        push: push.clone(),
        machines: machines.clone(),
        gate,
    };
    loop {
        let next = tokio::select! {
            notice = notices.recv() => match notice {
                Some(notice) => Next::Notice(notice),
                None => return,
            },
            Some(notice) = remote.recv() => Next::Remote(notice),
            Some(notice) = plugins.recv() => Next::Plugins(notice),
            Some(notice) = schedules.recv() => Next::Schedule(notice),
            Some(notice) = on_behalf.recv() => Next::OnBehalf(notice),
            _ = stopping.wait_for(|stopping| *stopping) => return,
        };
        let notice = match next {
            Next::Notice(notice) => notice,
            Next::OnBehalf(notice) | Next::Remote(FromRemote::Session(notice)) => {
                own.send(notice).await;
                continue;
            }
            Next::Remote(FromRemote::Plugins { machine, data }) => {
                match remote_plugins_push(&data, &machine, &machines.list()) {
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
            Next::Schedule(data) => {
                match ScheduleNotice::read(&data) {
                    Some(notice) => {
                        let (body, topic) = notice.push();
                        send(&push, body, topic).await;
                    }
                    None => push
                        .log
                        .error("Dropped a schedule notice: it can't be read."),
                }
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
        bus.publish(
            "session.notice",
            Some(&notice.session),
            event_data(&notice, &title),
        );
        drop((notes, bus));
        if notice.own {
            let notice = SessionNotice {
                machine: None,
                session: notice.session,
                title,
                kind: notice.kind,
                by_user: notice.by_user,
                again: notice.again,
                quota_until: notice.quota_until,
                for_worker: false,
            };
            own.send(notice).await;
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
