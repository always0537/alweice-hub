use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::Duration;

use futures_util::FutureExt;
use hub_base::bus::{Bus, BusEvent, Subscription};
use hub_machines::machines::datalink::LOCAL;
use hub_machines::machines::relay::RemoteEvent;
use serde::Deserialize;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::unconstrained;

use crate::act::{Listing, MailState, MailStatus, Quotas, RequestClosed, TeamSessions};
use crate::acting::Place;
use crate::check::Duties;
use crate::hubs::{Feed, Hubs};
use crate::live::{Event, LiveSessions, is_followed};

#[cfg(test)]
mod tests;

const RETRY_AFTER: Duration = Duration::from_secs(2);
const TEAM_MAIL: &str = "session.team_mail";
const REQUEST_CLOSED: &str = "session.request_closed";
const CATCH_UP_WITHIN: Duration = Duration::from_secs(5);

enum Told {
    Read(String),
    Finished {
        machine: String,
        begun: u64,
        read: Option<(Listing, Quotas)>,
    },
    CaughtUp(oneshot::Sender<()>),
}

#[derive(Clone)]
pub(crate) struct Follower(mpsc::UnboundedSender<Told>);

impl Follower {
    pub(crate) fn new() -> (Follower, FollowerInbox) {
        let (sender, told) = mpsc::unbounded_channel();
        (Follower(sender), FollowerInbox(told))
    }

    pub(crate) fn read_again(&self, machine: &str) {
        let _ = self.0.send(Told::Read(machine.to_string()));
    }

    pub(crate) async fn caught_up(&self) {
        let (sender, caught_up) = oneshot::channel();
        let _ = self.0.send(Told::CaughtUp(sender));
        let _ = tokio::time::timeout(CATCH_UP_WITHIN, caught_up).await;
    }
}

pub(crate) struct FollowerInbox(mpsc::UnboundedReceiver<Told>);

pub(crate) struct Following {
    pub live: Arc<LiveSessions>,
    pub here: Arc<dyn TeamSessions>,
    pub hubs: Arc<dyn Hubs>,
    pub bus: Weak<Bus>,
    pub follower: Follower,
    pub duties: Arc<dyn Duties>,
    pub closing: watch::Receiver<bool>,
}

impl Following {
    pub(crate) async fn run(self, FollowerInbox(mut told): FollowerInbox) {
        let mut closing = self.closing.clone();
        let mut task = Task {
            remote: self.hubs.feed(),
            following: self,
            reading: HashMap::new(),
            again: HashSet::new(),
            waiting: Vec::new(),
        };
        tokio::select! {
            () = task.follow(&mut told) => {}
            _ = closing.wait_for(|closing| *closing) => {}
        }
    }
}

struct Task {
    following: Following,
    remote: Box<dyn Feed>,
    reading: HashMap<String, u64>,
    again: HashSet<String>,
    waiting: Vec<oneshot::Sender<()>>,
}

fn event_here(event: &BusEvent) -> Event {
    Event {
        seq: event.seq,
        kind: event.kind.clone(),
        session: event.session.clone(),
        data: event.data.clone(),
        is_new: true,
    }
}

fn event_there(event: &RemoteEvent) -> Event {
    Event {
        seq: event.seq,
        kind: event.kind.clone(),
        session: event.session.clone(),
        data: event.data.clone(),
        is_new: event.is_new,
    }
}

impl Task {
    fn live(&self) -> &LiveSessions {
        &self.following.live
    }

    fn subscribe(&self) -> Option<Subscription> {
        let bus = self.following.bus.upgrade()?;
        Some(bus.subscribe(bus.seq(), None))
    }

    async fn follow(&mut self, told: &mut mpsc::UnboundedReceiver<Told>) {
        let Some(mut here) = self.subscribe() else {
            return;
        };
        self.seed().await;
        self.look_at_everything();
        loop {
            let is_cut_off = tokio::select! {
                event = here.next() => match event {
                    Some(event) => {
                        self.on_event_here(&event);
                        false
                    }
                    None => true,
                },
                event = self.remote.next() => {
                    self.on_event_there(event);
                    false
                }
                Some(told) = told.recv() => self.on_told(told, &mut here),
            };
            if is_cut_off {
                match self.subscribe() {
                    Some(again) => here = again,
                    None => return,
                }
                self.look_at_everything();
            }
        }
    }

    async fn seed(&mut self) {
        self.live().set_online(LOCAL, true);
        for machine in self.following.hubs.machines() {
            let list = self.following.hubs.last_list(&machine.id).await;
            let list = list.and_then(|list| serde_json::from_str(&list).ok());
            if let Some(list) = list.and_then(|list| Listing::read(&list)) {
                self.live().seed(&machine.id, list);
            }
        }
    }

    fn look_at_everything(&mut self) {
        self.read_anew(LOCAL);
        let machines = self.following.hubs.machines();
        for known in self.live().machines() {
            if known != LOCAL && machines.iter().all(|machine| machine.id != known) {
                self.forget(&known);
            }
        }
        for machine in machines {
            self.see(&machine.id, machine.is_online);
        }
    }

    fn see(&mut self, machine: &str, is_online: bool) {
        self.live().set_online(machine, is_online);
        if is_online {
            self.read_anew(machine);
        } else {
            self.reading.remove(machine);
        }
    }

    fn forget(&mut self, machine: &str) {
        self.reading.remove(machine);
        self.live().forget(machine);
    }

    fn on_event_here(&mut self, event: &BusEvent) {
        let id = event.data["id"].as_str();
        match (event.kind.as_str(), id) {
            ("machine.state", Some(id)) => {
                let is_connected = event.data["state"] == "connected";
                self.see(id, is_connected && event.data["compatible"] == true);
            }
            ("machine.resync", Some(id)) => self.on_other_run(id),
            ("machine.removed", Some(id)) => self.forget(id),
            (TEAM_MAIL, _) => self.on_mail_moved(LOCAL, &event_here(event)),
            (REQUEST_CLOSED, _) => self.on_request_closed(LOCAL, &event_here(event)),
            (kind, _) if is_followed(kind) => self.live().event(LOCAL, &event_here(event)),
            _ => {}
        }
    }

    fn on_event_there(&mut self, event: Option<Arc<RemoteEvent>>) {
        let Some(event) = event else {
            self.remote = self.following.hubs.feed();
            for machine in self.live().machines() {
                if machine != LOCAL && self.live().is_online(&machine) {
                    self.read_anew(&machine);
                }
            }
            return;
        };
        if event.kind == TEAM_MAIL {
            self.on_mail_moved(&event.machine, &event_there(&event));
        } else if event.kind == REQUEST_CLOSED {
            self.on_request_closed(&event.machine, &event_there(&event));
        } else if is_followed(&event.kind) {
            self.live().event(&event.machine, &event_there(&event));
        }
    }

    fn on_mail_moved(&self, machine: &str, event: &Event) {
        let status = MailStatus::deserialize(&event.data);
        if let (Some(session), Ok(status)) = (&event.session, status) {
            let to = Place::new(machine, session);
            if event.is_new && status.state == MailState::Read {
                self.live().mail_was_read(&to);
            }
            self.following.duties.mail_moved(&to, &status);
        }
    }

    fn on_request_closed(&self, machine: &str, event: &Event) {
        let closed = RequestClosed::deserialize(&event.data);
        if let (Some(session), Ok(closed)) = (&event.session, closed) {
            let worker = Place::new(machine, session);
            let duties = &self.following.duties;
            duties.request_closed(&worker, &closed, event.is_new);
        }
    }

    fn take_events_there(&mut self) {
        while let Some(event) = unconstrained(self.remote.next()).now_or_never() {
            self.on_event_there(event);
        }
    }

    fn on_other_run(&mut self, machine: &str) {
        self.take_events_there();
        if let Some(run) = self.following.hubs.run_of(machine) {
            self.live().runs_as(machine, &run);
        }
        if self.live().is_online(machine) {
            self.read_anew(machine);
        }
    }

    fn on_told(&mut self, told: Told, here: &mut Subscription) -> bool {
        match told {
            Told::Read(machine) => {
                self.read(&machine);
                false
            }
            Told::Finished {
                machine,
                begun,
                read,
            } => {
                self.finish(&machine, begun, read);
                false
            }
            Told::CaughtUp(caught_up) => {
                self.waiting.push(caught_up);
                self.catch_up(here)
            }
        }
    }

    fn catch_up(&mut self, here: &mut Subscription) -> bool {
        while let Some(event) = unconstrained(here.next()).now_or_never() {
            let Some(event) = event else {
                return true;
            };
            self.on_event_here(&event);
        }
        self.take_events_there();
        self.say_caught_up();
        false
    }

    fn say_caught_up(&mut self) {
        if self.live().is_whole(LOCAL) {
            for waiting in self.waiting.drain(..) {
                let _ = waiting.send(());
            }
        }
    }

    fn read_anew(&mut self, machine: &str) {
        self.live().not_whole(machine);
        self.reading.remove(machine);
        self.read(machine);
    }

    fn read(&mut self, machine: &str) {
        if self.reading.contains_key(machine) {
            self.again.insert(machine.to_string());
            return;
        }
        if !self.live().is_online(machine) {
            return;
        }
        let begun = self.live().begin_read(machine);
        self.reading.insert(machine.to_string(), begun);
        self.again.remove(machine);
        let side = match machine {
            LOCAL => self.following.here.clone(),
            machine => self.following.hubs.on(machine),
        };
        let (follower, machine) = (self.following.follower.clone(), machine.to_string());
        tokio::spawn(async move {
            let (list, quotas) = tokio::join!(side.list(), side.quotas());
            let read = list.ok().map(|list| (list, quotas.unwrap_or_default()));
            let _ = follower.0.send(Told::Finished {
                machine,
                begun,
                read,
            });
        });
    }

    fn finish(&mut self, machine: &str, begun: u64, read: Option<(Listing, Quotas)>) {
        if self.reading.get(machine) != Some(&begun) {
            return;
        }
        self.reading.remove(machine);
        match read {
            Some((list, quotas)) => {
                self.live().finish_read(machine, begun, list, quotas);
                if self.again.remove(machine) {
                    self.read(machine);
                }
                self.say_caught_up();
            }
            None => self.retry(machine),
        }
    }

    fn retry(&self, machine: &str) {
        let (follower, machine) = (self.following.follower.clone(), machine.to_string());
        tokio::spawn(async move {
            tokio::time::sleep(RETRY_AFTER).await;
            follower.read_again(&machine);
        });
    }
}
