use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use hub_base::bus::Bus;
use hub_base::log::Log;
use hub_machines::machines::relay::RemoteEvent;
use hub_machines::push::SessionNotice;
use serde_json::{Value, json};
use tokio::sync::{Notify, Semaphore, broadcast, watch};

use crate::act::{
    ActError, Agents, LeadAnswer, Listing, MailState, MailStatus, NewRun, NewWorker, Quotas,
    Report, RequestClosed, RunTo, StartedRun, TeamMail, TeamSessions,
};
use crate::acting::{Acting, Place};
use crate::changes::{TeamChanges, duties};
use crate::check::{Check, Duties, Hub};
use crate::decisions::Decisions;
use crate::follow::{Follower, Following};
use crate::hubs::{Feed, Hubs, Machine};
use crate::live::{LiveSessions, Seen};
use crate::notices::Notices;
use crate::session::{Ask, HandedBy, Member, Session, Team};
use crate::state::Inner;

pub(crate) const HERE: &str = "local";
pub(crate) const THERE: &str = "m1";
pub(crate) const HUB_HERE: &str = "01HUB";
pub(crate) const HUB_THERE: &str = "01HUC";
pub(crate) const WITHIN: Duration = Duration::from_secs(20);

pub(crate) fn own() -> Hub {
    Hub {
        id: HUB_HERE.to_string(),
        machine: "OFFICE-PC".to_string(),
    }
}

pub(crate) fn view(id: &str) -> Value {
    json!({"id": id, "agentId": "A1", "agentName": "Work", "title": id, "cwd": "/srv",
           "updatedAt": 1, "state": "running", "turnRunning": false, "background": [],
           "owner": "self", "lead": null, "team": null, "report": null, "asks": []})
}

pub(crate) fn with(id: &str, fields: Value) -> Value {
    let mut view = view(id);
    for (key, value) in fields.as_object().unwrap() {
        view[key] = value.clone();
    }
    view
}

pub(crate) fn agent(id: &str, name: &str) -> Value {
    json!({"id": id, "name": name, "kindName": "Codex CLI", "status": "ok",
           "hint": null, "isDefaultDir": true, "dirPath": "/home/me/.codex"})
}

type Failing = Box<dyn FnMut(&str) -> Option<ActError> + Send>;

pub(crate) struct FakeSide {
    machine: String,
    run: Mutex<String>,
    seq: Mutex<u64>,
    sessions: Mutex<Vec<Value>>,
    agents: Mutex<Value>,
    opened: Mutex<Vec<(NewWorker, Value)>>,
    mails: Mutex<Vec<(String, TeamMail)>>,
    runs: Mutex<Vec<NewRun>>,
    mail_state: Mutex<MailState>,
    mail_states: Mutex<HashMap<String, MailState>>,
    calls: Mutex<Vec<String>>,
    failing: Mutex<Failing>,
    lists: watch::Sender<usize>,
    gate: Mutex<Option<Arc<Semaphore>>>,
    tells_hubs_apart: Mutex<bool>,
}

impl FakeSide {
    fn new(machine: &str) -> Arc<FakeSide> {
        Arc::new(FakeSide {
            machine: machine.to_string(),
            run: Mutex::new("r1".to_string()),
            seq: Mutex::default(),
            sessions: Mutex::default(),
            agents: Mutex::new(json!({"agents": [agent("A1", "Work")], "defaultAgentId": "A1"})),
            opened: Mutex::default(),
            mails: Mutex::default(),
            runs: Mutex::default(),
            mail_state: Mutex::new(MailState::Waiting),
            mail_states: Mutex::default(),
            calls: Mutex::default(),
            failing: Mutex::new(Box::new(|_| None)),
            lists: watch::Sender::new(0),
            gate: Mutex::default(),
            tells_hubs_apart: Mutex::default(),
        })
    }

    pub(crate) fn hold(&self, views: &[Value]) {
        *self.sessions.lock().unwrap() = views.to_vec();
    }

    pub(crate) fn have_agents(&self, agents: &[Value], default: Option<&str>) {
        *self.agents.lock().unwrap() = json!({"agents": agents, "defaultAgentId": default});
    }

    pub(crate) fn runs_as(&self, run: &str) {
        *self.run.lock().unwrap() = run.to_string();
        *self.seq.lock().unwrap() = 0;
    }

    pub(crate) fn fail(&self, failing: impl FnMut(&str) -> Option<ActError> + Send + 'static) {
        *self.failing.lock().unwrap() = Box::new(failing);
    }

    pub(crate) fn hold_the_calls(&self) -> Arc<Semaphore> {
        let gate = Arc::new(Semaphore::new(0));
        *self.gate.lock().unwrap() = Some(gate.clone());
        gate
    }

    pub(crate) fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    pub(crate) fn take_mails(&self) -> Vec<(String, TeamMail)> {
        std::mem::take(&mut self.mails.lock().unwrap())
    }

    fn launched(&self) -> HashMap<String, String> {
        let sessions = self.sessions.lock().unwrap();
        let own = sessions.iter().filter(|view| view["owner"] == "self");
        let id = |view: &Value| view["id"].as_str().unwrap().to_string();
        own.map(|view| (id(view), "self".to_string())).collect()
    }

    pub(crate) fn opened(&self) -> Vec<NewWorker> {
        let opened = self.opened.lock().unwrap();
        opened.iter().map(|(worker, _)| worker.clone()).collect()
    }

    pub(crate) fn answer_mail_with(&self, state: MailState) {
        *self.mail_state.lock().unwrap() = state;
    }

    pub(crate) fn mail_is(&self, id: &str, state: MailState) {
        let mut states = self.mail_states.lock().unwrap();
        states.insert(id.to_string(), state);
    }

    pub(crate) fn mails(&self) -> Vec<(String, TeamMail)> {
        self.mails.lock().unwrap().clone()
    }

    pub(crate) fn runs(&self) -> Vec<NewRun> {
        self.runs.lock().unwrap().clone()
    }

    pub(crate) fn lists_begun(&self) -> watch::Receiver<usize> {
        self.lists.subscribe()
    }

    pub(crate) fn change(&self, id: &str, fields: &Value) -> u64 {
        for view in self.sessions.lock().unwrap().iter_mut() {
            if view["id"] == id {
                for (key, value) in fields.as_object().unwrap() {
                    view[key] = value.clone();
                }
            }
        }
        let mut seq = self.seq.lock().unwrap();
        *seq += 1;
        *seq
    }

    async fn called(&self, call: String) -> Result<(), ActError> {
        let gate = self.gate.lock().unwrap().clone();
        let failed = (self.failing.lock().unwrap())(&call);
        self.calls.lock().unwrap().push(call);
        if let Some(gate) = gate {
            gate.acquire().await.unwrap().forget();
        }
        failed.map_or(Ok(()), Err)
    }

    async fn changed(&self, what: &str, id: &str, fields: Value) -> Result<Session, ActError> {
        self.called(format!("{what} {id} {fields}")).await?;
        self.now(id, &fields)
    }

    fn now(&self, id: &str, fields: &Value) -> Result<Session, ActError> {
        self.change(id, fields);
        let sessions = self.sessions.lock().unwrap();
        let view = sessions.iter().find(|view| view["id"] == id);
        view.and_then(Session::read)
            .ok_or_else(|| ActError::refused("SESSION_NOT_FOUND", "Session not found."))
    }

    pub(crate) fn tell_hubs_apart(&self) {
        *self.tells_hubs_apart.lock().unwrap() = true;
    }

    fn knows_hubs(&self) -> bool {
        *self.tells_hubs_apart.lock().unwrap()
    }

    fn may_talk(&self, session: &str) -> Result<(), ActError> {
        let owner = self.field(session, "owner");
        if self.knows_hubs() && !owner.is_null() && owner != "self" {
            let elsewhere = "This session was started by another Hub.";
            return Err(ActError::refused("STARTED_ELSEWHERE", elsewhere));
        }
        Ok(())
    }

    fn field(&self, id: &str, key: &str) -> Value {
        let sessions = self.sessions.lock().unwrap();
        let view = sessions.iter().find(|view| view["id"] == id);
        view.map(|view| view[key].clone()).unwrap_or_default()
    }
}

#[async_trait]
impl TeamSessions for FakeSide {
    async fn list(&self) -> Result<Listing, ActError> {
        let list = {
            let sessions = self.sessions.lock().unwrap();
            let sessions = sessions.iter().filter_map(Session::read).collect();
            Listing {
                sessions,
                seq: *self.seq.lock().unwrap(),
                run: self.run.lock().unwrap().clone(),
            }
        };
        self.lists.send_modify(|lists| *lists += 1);
        let gate = self.gate.lock().unwrap().clone();
        if let Some(gate) = gate {
            gate.acquire().await.unwrap().forget();
        }
        let failed = (self.failing.lock().unwrap())("list");
        failed.map_or(Ok(list), Err)
    }

    async fn quotas(&self) -> Result<Quotas, ActError> {
        Ok(Quotas::default())
    }

    async fn agents(&self) -> Result<Agents, ActError> {
        let agents = self.agents.lock().unwrap().clone();
        serde_json::from_value(agents).map_err(|_| ActError::Unknown)
    }

    async fn create(&self, worker: NewWorker) -> Result<Session, ActError> {
        let done = self.called(format!("create {}", worker.id)).await;
        if let Err(ActError::Offline { .. } | ActError::Refused { .. }) = done {
            return done.map(|()| Session::default());
        }
        let mut opened = self.opened.lock().unwrap();
        let first = opened.iter().find(|(known, _)| known.id == worker.id);
        let view = first.map(|(_, view)| view.clone()).unwrap_or_else(|| {
            let id = match opened.len() {
                0 => format!("W-{}", self.machine),
                before => format!("W-{}-{before}", self.machine),
            };
            let lead = json!(worker.lead.member);
            let view = with(&id, json!({"title": worker.title, "lead": lead}));
            self.sessions.lock().unwrap().push(view.clone());
            opened.push((worker, view.clone()));
            view
        });
        done?;
        Session::read(&view).ok_or(ActError::Unknown)
    }

    async fn set_lead(&self, session: &str, lead: Option<Member>) -> Result<Session, ActError> {
        self.changed("set_lead", session, json!({ "lead": lead }))
            .await
    }

    async fn set_team(
        &self,
        session: &str,
        team: Option<Team>,
        was: Option<String>,
    ) -> Result<Session, ActError> {
        let fields = json!({ "team": team });
        self.called(format!("set_team {session} {fields}")).await?;
        if self.knows_hubs() && self.field(session, "team")["hub"].as_str() != was.as_deref() {
            let taken = "Another Hub runs this team now.";
            return Err(ActError::refused("TEAM_TAKEN", taken));
        }
        self.now(session, &fields)
    }

    async fn report(&self, session: &str) -> Result<Report, ActError> {
        self.called(format!("report {session}")).await?;
        self.may_talk(session)?;
        let sessions = self.sessions.lock().unwrap();
        let view = sessions.iter().find(|view| view["id"] == session);
        let mut report = json!({"no": 0, "read": 0, "state": null, "reason": null,
                                "background": 2, "reply": format!("{session} is on it"),
                                "userSaid": ["Hurry"]});
        for part in ["report", "told"] {
            let part = view.map(|view| view[part].clone()).unwrap_or_default();
            for (key, value) in part.as_object().into_iter().flatten() {
                report[key] = value.clone();
            }
        }
        serde_json::from_value(report).map_err(|_| ActError::Unknown)
    }

    async fn read(&self, session: &str, no: i64) -> Result<(), ActError> {
        self.called(format!("read {session} {no}")).await?;
        self.may_talk(session)?;
        let mut sessions = self.sessions.lock().unwrap();
        let view = sessions.iter_mut().find(|view| view["id"] == session);
        view.unwrap()["report"]["read"] = json!(no);
        Ok(())
    }

    async fn mail(&self, session: &str, mail: TeamMail) -> Result<MailStatus, ActError> {
        self.called(format!("mail {session} {}", mail.id)).await?;
        self.may_talk(session)?;
        let known = self.mail_states.lock().unwrap().get(&mail.id).copied();
        let state = known.unwrap_or(*self.mail_state.lock().unwrap());
        let id = mail.id.clone();
        let mut mails = self.mails.lock().unwrap();
        mails.push((session.to_string(), mail));
        Ok(MailStatus { id, state })
    }

    async fn stop(&self, session: &str) -> Result<(), ActError> {
        self.called(format!("stop {session}")).await
    }

    async fn end(&self, session: &str) -> Result<(), ActError> {
        self.called(format!("end {session}")).await
    }

    async fn ask_user(
        &self,
        session: &str,
        request: &str,
        by: HandedBy,
        note: Option<String>,
    ) -> Result<(), ActError> {
        let (by, note) = (json!(by), json!(note));
        self.called(format!("ask_user {session} {request} {by} {note}"))
            .await?;
        self.may_talk(session)
    }

    async fn answer(
        &self,
        session: &str,
        request: &str,
        answer: LeadAnswer,
    ) -> Result<(), ActError> {
        let answer = json!(answer);
        self.called(format!("answer {session} {request} {answer}"))
            .await
    }

    async fn take_over(&self, session: &str) -> Result<Session, ActError> {
        self.called(format!("take_over {session}")).await?;
        if self.field(session, "state") == "ended" {
            return Err(ActError::refused(
                "SESSION_ENDED",
                "This session has ended.",
            ));
        }
        self.now(session, &json!({"owner": "self"}))
    }

    async fn resume(&self, session: &str) -> Result<Session, ActError> {
        self.called(format!("resume {session}")).await?;
        self.now(session, &json!({"state": "running", "owner": "self"}))
    }

    async fn remove(&self, session: &str) -> Result<(), ActError> {
        self.called(format!("remove {session}")).await?;
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|view| view["id"] != session);
        Ok(())
    }

    async fn remove_agent(&self, agent: &str) -> Result<(), ActError> {
        self.called(format!("remove_agent {agent}")).await
    }

    async fn start_run(&self, run: NewRun) -> Result<StartedRun, ActError> {
        self.called(format!("start_run {}", run.id)).await?;
        let session = match &run.to {
            RunTo::Session(session) => session.clone(),
            RunTo::New { .. } => format!("S-{}", self.machine),
        };
        let id = run.id.to_string();
        self.runs.lock().unwrap().push(run);
        Ok(StartedRun { id, session })
    }
}

pub(crate) struct FakeHubs {
    machines: Mutex<Vec<Machine>>,
    there: Arc<FakeSide>,
    events: broadcast::Sender<Arc<RemoteEvent>>,
    last_lists: Mutex<HashMap<String, String>>,
    asked_to_reach: Mutex<Vec<String>>,
    reached: watch::Sender<Option<bool>>,
}

struct FakeFeed(broadcast::Receiver<Arc<RemoteEvent>>);

#[async_trait]
impl Feed for FakeFeed {
    async fn next(&mut self) -> Option<Arc<RemoteEvent>> {
        self.0.recv().await.ok()
    }
}

#[async_trait]
impl Hubs for FakeHubs {
    fn machines(&self) -> Vec<Machine> {
        self.machines.lock().unwrap().clone()
    }

    async fn reach(&self, machine: &str) -> bool {
        let asked = || self.asked_to_reach.lock().unwrap();
        asked().push(machine.to_string());
        let mut reached = self.reached.subscribe();
        let reached = reached.wait_for(Option::is_some).await.unwrap();
        reached.unwrap()
    }

    fn on(&self, _machine: &str) -> Arc<dyn TeamSessions> {
        self.there.clone()
    }

    fn feed(&self) -> Box<dyn Feed> {
        Box::new(FakeFeed(self.events.subscribe()))
    }

    fn run_of(&self, _machine: &str) -> Option<String> {
        let machines = self.machines.lock().unwrap();
        let is_heard = machines.first().is_some_and(|machine| machine.is_online);
        is_heard.then(|| self.there.run.lock().unwrap().clone())
    }

    async fn last_list(&self, machine: &str) -> Option<String> {
        self.last_lists.lock().unwrap().get(machine).cloned()
    }

    async fn owners_on(&self, _machine: &str) -> HashMap<String, String> {
        self.there.launched()
    }
}

#[derive(Default)]
pub(crate) struct Given(OnceLock<Arc<dyn Duties>>);

impl Duties for Given {
    fn result_unread(&self, _lead: &Place, _worker: &Place) {}

    fn asks_the_lead(&self, _lead: &Place, _worker: &Place, _asks: &[Ask]) {}

    fn worker_gone(&self, _lead: &Place, _worker: &Member) {}

    fn lead_gone(&self, _worker: &Place, _lead: &Member) {}

    fn mail_moved(&self, lead: &Place, status: &MailStatus) {
        if let Some(duties) = self.0.get() {
            duties.mail_moved(lead, status);
        }
    }

    fn request_closed(&self, worker: &Place, closed: &RequestClosed, is_new: bool) {
        if let Some(duties) = self.0.get() {
            duties.request_closed(worker, closed, is_new);
        }
    }
}

#[derive(Default)]
pub(crate) struct FakeNotices(Mutex<Vec<SessionNotice>>);

impl FakeNotices {
    fn tell(&self, notice: SessionNotice) {
        self.0.lock().unwrap().push(notice);
    }

    pub(crate) fn sent(&self) -> Vec<SessionNotice> {
        self.0.lock().unwrap().clone()
    }
}

pub(crate) const CAPACITY: usize = 4;

pub(crate) struct World {
    pub bus: Arc<Bus>,
    pub here: Arc<FakeSide>,
    pub there: Arc<FakeSide>,
    pub hubs: Arc<FakeHubs>,
    pub live: Arc<LiveSessions>,
    pub acting: Arc<Acting>,
    pub follower: Follower,
    pub notices: Arc<FakeNotices>,
    duties: Arc<Given>,
    closing: watch::Sender<bool>,
    dir: tempfile::TempDir,
}

impl World {
    pub(crate) fn with(before: impl FnOnce(&FakeSide, &FakeSide, &FakeHubs)) -> World {
        let bus = Arc::new(Bus::new());
        bus.set_capacity(CAPACITY);
        let (here, there) = (FakeSide::new(HERE), FakeSide::new(THERE));
        let hubs = Arc::new(FakeHubs {
            machines: Mutex::default(),
            there: there.clone(),
            events: broadcast::channel(CAPACITY).0,
            last_lists: Mutex::default(),
            asked_to_reach: Mutex::default(),
            reached: watch::Sender::new(Some(false)),
        });
        hubs.set_machine(false);
        before(&here, &there, &hubs);
        let live = Arc::new(LiveSessions::default());
        let (follower, inbox) = Follower::new();
        let acting = Arc::new(Acting::new(
            HUB_HERE,
            hubs.clone(),
            live.clone(),
            follower.clone(),
        ));
        acting.set_here(here.clone());
        let (closing, closing_rx) = watch::channel(false);
        let duties = Arc::new(Given::default());
        let following = Following {
            live: live.clone(),
            here: here.clone(),
            hubs: hubs.clone(),
            bus: Arc::downgrade(&bus),
            follower: follower.clone(),
            duties: duties.clone(),
            closing: closing_rx,
        };
        tokio::spawn(following.run(inbox));
        World {
            bus,
            here,
            there,
            hubs,
            live,
            acting,
            follower,
            notices: Arc::default(),
            duties,
            closing,
            dir: tempfile::tempdir().unwrap(),
        }
    }

    pub(crate) async fn known(here: &[Value], there: &[Value]) -> World {
        let world = World::with(|side, other, hubs| {
            side.hold(here);
            other.hold(there);
            hubs.set_machine(true);
        });
        let read = |live: &LiveSessions| live.is_whole(HERE) && live.is_whole(THERE);
        world.wait("both lists", read).await;
        world
    }

    pub(crate) fn changes(&self) -> Arc<TeamChanges> {
        self.changes_of(own())
    }

    pub(crate) fn changes_of(&self, own: Hub) -> Arc<TeamChanges> {
        Arc::new(TeamChanges {
            own,
            live: self.live.clone(),
            hubs: self.hubs.clone(),
            acting: self.acting.clone(),
            follower: self.follower.clone(),
            turns: Arc::default(),
            log: Log::new(self.dir.path()),
            unfinished: Mutex::default(),
            unsure: Mutex::default(),
            undone: Mutex::default(),
        })
    }

    pub(crate) fn start_checking(&self, teams: &Inner) {
        let duties = duties(&teams.changes, &teams.decisions, &teams.closing);
        let _ = self.duties.0.set(duties.clone());
        let check = Check {
            own: teams.own.clone(),
            live: teams.live.clone(),
            hubs: teams.hubs.clone(),
            acting: teams.acting.clone(),
            follower: teams.follower.clone(),
            turns: teams.turns.clone(),
            duties,
            log: teams.log.clone(),
            closing: teams.closing.clone(),
        };
        tokio::spawn(Arc::new(check).run());
    }

    pub(crate) fn teams(&self) -> Arc<Inner> {
        self.teams_of(own())
    }

    pub(crate) fn teams_of(&self, own: Hub) -> Arc<Inner> {
        let changes = self.changes_of(own.clone());
        let decisions = Decisions::new(changes.clone(), self.closing.subscribe());
        let told = self.notices.clone();
        Arc::new(Inner {
            own: own.clone(),
            acting: self.acting.clone(),
            hubs: self.hubs.clone(),
            live: self.live.clone(),
            follower: self.follower.clone(),
            inbox: Mutex::default(),
            turns: changes.turns.clone(),
            changes: changes.clone(),
            decisions,
            notices: Arc::new(Notices {
                own: own.id,
                live: self.live.clone(),
                follower: self.follower.clone(),
                acting: self.acting.clone(),
                turns: changes.turns.clone(),
                tell: Arc::new(move |notice| told.tell(notice)),
                log: Log::new(self.dir.path()),
                leads: Mutex::default(),
                wake: Notify::new(),
            }),
            passing: Mutex::default(),
            bus: Arc::downgrade(&self.bus),
            log: Log::new(self.dir.path()),
            closing: self.closing.subscribe(),
        })
    }

    pub(crate) fn connect(&self) {
        self.hubs.set_machine(true);
        self.say_state("connected");
    }

    pub(crate) fn disconnect(&self) {
        self.hubs.set_machine(false);
        self.say_state("offline");
    }

    pub(crate) async fn take_off_the_list(&self) {
        self.hubs.machines.lock().unwrap().clear();
        self.bus
            .publish("machine.removed", None, json!({"id": THERE}));
        let is_gone = |live: &LiveSessions| !live.machines().contains(&THERE.to_string());
        self.wait("the machine to be forgotten", is_gone).await;
    }

    pub(crate) async fn lose_the_machine(&self) {
        self.disconnect();
        self.wait("the machine to go", |live| !live.is_online(THERE))
            .await;
        self.hubs.keep_connecting();
    }

    pub(crate) async fn come_back_once_asked(&self) {
        while self.hubs.asked_to_reach().is_empty() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        self.connect();
        self.hubs.reached.send_replace(Some(true));
    }

    fn say_state(&self, state: &str) {
        let data = json!({"id": THERE, "state": state, "compatible": true});
        self.bus.publish("machine.state", None, data);
    }

    pub(crate) fn change_here(&self, id: &str, fields: Value) {
        self.here.change(id, &fields);
        self.say_here("session.patch", id, fields);
    }

    pub(crate) fn say_here(&self, kind: &str, id: &str, data: Value) {
        let last = *self.here.seq.lock().unwrap();
        while self.bus.seq() < last {
            self.bus.publish("session.text", Some(id), json!({}));
        }
        let seq = self.bus.publish(kind, Some(id), data);
        *self.here.seq.lock().unwrap() = seq;
    }

    pub(crate) fn change_there(&self, id: &str, fields: Value) {
        let seq = self.there.change(id, &fields);
        self.say_there(seq, id, fields);
    }

    pub(crate) fn say_there(&self, seq: u64, id: &str, data: Value) {
        self.hubs.say(seq, "session.patch", id, data);
    }

    pub(crate) async fn wait_for(&self, machine: &str, id: &str, holds: impl Fn(&Seen) -> bool) {
        let place = Place::new(machine, id);
        self.wait(id, |live| live.get(&place).is_some_and(|seen| holds(&seen)))
            .await;
    }

    pub(crate) async fn wait(&self, what: &str, holds: impl Fn(&LiveSessions) -> bool) {
        let waiting = self.live.wait_until(holds);
        let waited = tokio::time::timeout(WITHIN, waiting).await;
        assert!(waited.is_ok(), "{what}: {:?}", self.live.all());
    }
}

impl FakeHubs {
    pub(crate) fn keep_connecting(&self) {
        self.reached.send_replace(None);
    }

    pub(crate) fn asked_to_reach(&self) -> Vec<String> {
        self.asked_to_reach.lock().unwrap().clone()
    }

    pub(crate) fn add_offline_machine(&self, id: &str, name: &str) {
        self.machines.lock().unwrap().push(Machine {
            id: id.to_string(),
            name: name.to_string(),
            hub: Some(format!("hub-{id}")),
            is_online: false,
            has_teams: true,
        });
    }

    pub(crate) fn set_machine(&self, is_online: bool) {
        *self.machines.lock().unwrap() = vec![Machine {
            id: THERE.to_string(),
            name: "dev-box".to_string(),
            hub: Some(HUB_THERE.to_string()),
            is_online,
            has_teams: true,
        }];
    }

    pub(crate) fn remember(&self, machine: &str, views: &[Value]) {
        let list = json!({"sessions": views, "seq": 90, "run": "r0"}).to_string();
        let mut lists = self.last_lists.lock().unwrap();
        lists.insert(machine.to_string(), list);
    }

    pub(crate) fn say(&self, seq: u64, kind: &str, id: &str, data: Value) {
        self.relay(true, seq, kind, id, data);
    }

    pub(crate) fn relay(&self, is_new: bool, seq: u64, kind: &str, id: &str, data: Value) {
        let _ = self.events.send(Arc::new(RemoteEvent {
            machine: THERE.to_string(),
            seq,
            kind: kind.to_string(),
            session: Some(id.to_string()),
            data,
            is_new,
        }));
    }
}
