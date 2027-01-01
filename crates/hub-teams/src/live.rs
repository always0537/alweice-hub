use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::Deserialize;
use serde_json::Value;
use tokio::sync::watch;

use crate::act::{AgentQuota, Listing, Pause, Quotas};
use crate::acting::Place;
use crate::session::{Reports, Session, SessionState};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Change {
    Nothing,
    Something,
    OfTeams,
}

#[derive(Debug, Clone)]
pub(crate) struct Event {
    pub seq: u64,
    pub kind: String,
    pub session: Option<String>,
    pub data: Value,
    pub is_new: bool,
}

const QUOTA: &str = "agent.quota";
const RENAMED: &str = "agent.renamed";
const TURN_ENDED: &str = "session.turn_ended";
const OF_SESSIONS: [&str; 5] = [
    "session.added",
    "session.updated",
    "session.patch",
    "session.state",
    "session.removed",
];

pub(crate) fn is_followed(kind: &str) -> bool {
    [QUOTA, RENAMED, TURN_ENDED].contains(&kind) || OF_SESSIONS.contains(&kind)
}

struct Ordered {
    is_turn_over: bool,
    no: i64,
}

struct Kept {
    session: Session,
    acted: Option<u64>,
    ordered: Option<Ordered>,
    is_new: bool,
    runs_since: u64,
    result_since: u64,
    turns_over: u64,
    last_end: Option<TurnEnd>,
    lost_hold: Option<String>,
    is_about_to_run: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnEnd {
    pub seq: u64,
    pub is_told: bool,
}

fn last_no(session: &Session) -> i64 {
    session.report.map_or(0, |report| report.no)
}

fn is_same_for_teams(one: &Session, other: &Session) -> bool {
    one.lead == other.lead
        && one.team == other.team
        && one.report == other.report
        && one.asks == other.asks
}

impl Kept {
    fn new(session: Session, now: u64) -> Kept {
        Kept {
            session,
            acted: None,
            ordered: None,
            is_new: false,
            runs_since: 0,
            result_since: now,
            turns_over: 0,
            last_end: None,
            lost_hold: None,
            is_about_to_run: false,
        }
    }

    fn note_what_happened(&mut self, session: &Session, now: u64) {
        let was = &self.session;
        if was.state == SessionState::Ended && session.state != SessionState::Ended {
            self.runs_since = now;
        }
        if last_no(session) > last_no(was) {
            self.result_since = now;
        }
        if was.turn_running && !session.turn_running {
            self.turns_over += 1;
        }
    }

    fn set(&mut self, mut session: Session, now: u64) -> Change {
        if let (Some(was), Some(now)) = (self.session.report, session.report) {
            session.report = Some(Reports {
                no: was.no.max(now.no),
                read: was.read.max(now.read),
            });
        }
        let change = if session == self.session {
            Change::Nothing
        } else if is_same_for_teams(&session, &self.session) {
            Change::Something
        } else {
            Change::OfTeams
        };
        self.note_what_happened(&session, now);
        if session.owner != self.session.owner {
            self.last_end = None;
        }
        if session.lead.is_some() {
            self.lost_hold = None;
        } else if session.team.is_none()
            && let Some(team) = self.session.team.take_if(|team| team.held)
        {
            self.lost_hold = Some(team.hub);
        }
        self.session = session;
        self.look_at_marks();
        change
    }

    fn look_at_marks(&mut self) {
        let session = &self.session;
        let has_begun = session.turn_running || last_no(session) > 0;
        if has_begun || session.state == SessionState::Ended {
            self.is_new = false;
        }
        if session.turn_running || session.state == SessionState::Ended {
            self.is_about_to_run = false;
        }
        let Some(ordered) = &mut self.ordered else {
            return;
        };
        let came_too_late = session
            .report
            .is_some_and(|report| report.no > ordered.no && report.read < report.no);
        if came_too_late || (session.turn_running && ordered.is_turn_over) {
            self.ordered = None;
        } else if !session.turn_running {
            ordered.is_turn_over = true;
        }
    }

    fn is_working(&self) -> bool {
        let session = &self.session;
        session.state != SessionState::Ended
            && self.ordered.is_none()
            && (self.is_new || session.turn_running || session.background > 0)
    }
}

struct Reading {
    begun: u64,
    since: Vec<Event>,
}

#[derive(Default)]
struct Side {
    now: u64,
    is_online: bool,
    run: String,
    seq: u64,
    quota_seq: u64,
    whole_since: Option<u64>,
    was_read: bool,
    times_lost: u64,
    reading: Option<Reading>,
    sessions: BTreeMap<String, Kept>,
    removed: HashMap<String, u64>,
    quotas: HashMap<String, AgentQuota>,
    renamed: HashMap<String, String>,
}

impl Side {
    fn show(&self, machine: &str, kept: &Kept) -> Seen {
        Seen {
            place: Place::new(machine, &kept.session.id),
            session: kept.session.clone(),
            is_online: self.is_online,
            is_working: kept.is_working(),
            is_new: kept.is_new,
            was_read: self.was_read,
            last_end: kept.last_end,
            lost_hold: kept.lost_hold.clone(),
            is_about_to_run: kept.is_about_to_run,
            is_told_to_stop: kept.ordered.is_some(),
        }
    }

    fn apply(&mut self, event: &Event) -> Change {
        if event.kind == QUOTA {
            return self.apply_quota(event);
        }
        if event.kind == RENAMED {
            return self.apply_name(event);
        }
        let Some(id) = &event.session else {
            return Change::Nothing;
        };
        if event.kind == TURN_ENDED {
            self.note_turn_end(id, event);
            return Change::Nothing;
        }
        let was_acted_on = self
            .sessions
            .get(id)
            .is_some_and(|kept| kept.acted.is_some());
        if event.seq <= self.seq || was_acted_on || self.removed.contains_key(id) {
            return Change::Nothing;
        }
        match (event.kind.as_str(), self.sessions.contains_key(id)) {
            ("session.removed", true) => {
                self.sessions.remove(id);
                Change::OfTeams
            }
            ("session.added" | "session.updated", false) => {
                let Some(session) = self.read_view(&event.data) else {
                    return Change::Nothing;
                };
                self.rename_agent(&session.agent_id, &session.agent_name);
                let kept = Kept::new(session, self.now);
                self.sessions.insert(id.clone(), kept);
                Change::OfTeams
            }
            ("session.added" | "session.updated", true) => {
                let Some(session) = self.read_view(&event.data) else {
                    return Change::Nothing;
                };
                let (agent, name) = (session.agent_id.clone(), session.agent_name.clone());
                let renamed = self.rename_agent(&agent, &name);
                let kept = self.sessions.get_mut(id);
                kept.map_or(renamed, |kept| kept.set(session, self.now).max(renamed))
            }
            ("session.patch" | "session.state", true) => {
                let Some(kept) = self.sessions.get_mut(id) else {
                    return Change::Nothing;
                };
                let mut session = kept.session.clone();
                session.change(&event.data);
                kept.set(session, self.now)
            }
            _ => Change::Nothing,
        }
    }

    fn note_turn_end(&mut self, id: &str, event: &Event) {
        let Some(kept) = self.sessions.get_mut(id) else {
            return;
        };
        kept.is_about_to_run = false;
        if event.is_new && kept.last_end.is_none_or(|end| end.seq < event.seq) {
            kept.last_end = Some(TurnEnd {
                seq: event.seq,
                is_told: event.data["reason"] != "interrupted" && event.data["byHub"] != true,
            });
        }
    }

    fn read_view(&self, view: &Value) -> Option<Session> {
        let mut session = Session::read(view)?;
        if let Some(name) = self.renamed.get(&session.agent_id) {
            session.agent_name.clone_from(name);
        }
        Some(session)
    }

    fn apply_name(&mut self, event: &Event) -> Change {
        let (id, name) = (event.data["id"].as_str(), event.data["name"].as_str());
        match (id, name) {
            (Some(id), Some(name)) if event.seq > self.seq => {
                self.renamed.insert(id.to_string(), name.to_string());
                self.rename_agent(id, name)
            }
            _ => Change::Nothing,
        }
    }

    fn rename_agent(&mut self, id: &str, name: &str) -> Change {
        let mut change = Change::Nothing;
        for kept in self.sessions.values_mut() {
            let session = &mut kept.session;
            if session.agent_id == id && session.agent_name != name {
                session.agent_name = name.to_string();
                change = Change::Something;
            }
        }
        change
    }

    fn apply_quota(&mut self, event: &Event) -> Change {
        let Ok(quota) = AgentQuota::deserialize(&event.data) else {
            return Change::Nothing;
        };
        if event.seq <= self.quota_seq {
            return Change::Nothing;
        }
        self.quotas.insert(quota.agent_id.clone(), quota);
        Change::Something
    }

    fn lost_holds(&self) -> HashMap<String, Option<String>> {
        let without_team = self.sessions.iter();
        without_team
            .filter(|(_, kept)| kept.session.team.is_none())
            .map(|(id, kept)| (id.clone(), kept.lost_hold.clone()))
            .collect()
    }

    fn keep_lost_holds(&mut self, without_team: HashMap<String, Option<String>>) {
        for (id, lost_hold) in without_team {
            if let Some(kept) = self.sessions.get_mut(&id)
                && kept.session.team.is_none()
                && kept.session.lead.is_none()
            {
                kept.lost_hold = lost_hold;
            }
        }
    }

    fn take_list(&mut self, begun: u64, sessions: Vec<Session>) {
        let mut before = std::mem::take(&mut self.sessions);
        self.removed.retain(|_, at| *at > begun);
        for session in sessions {
            if self.removed.contains_key(&session.id) {
                continue;
            }
            let id = session.id.clone();
            let kept = match before.remove(&id) {
                Some(kept) if kept.acted.is_some_and(|at| at > begun) => kept,
                Some(mut kept) => {
                    kept.acted = None;
                    kept.set(session, self.now);
                    kept
                }
                None => Kept::new(session, self.now),
            };
            self.sessions.insert(id, kept);
        }
        before.retain(|_, kept| kept.acted.is_some_and(|at| at > begun));
        self.sessions.append(&mut before);
    }
}

#[derive(Default)]
struct Live {
    clock: u64,
    machines: BTreeMap<String, Side>,
    named: HashMap<(String, String), u64>,
    last_seen: HashMap<String, Session>,
    opening: Vec<BeingOpened>,
}

impl Live {
    fn note_names(&mut self) {
        let sides = self.machines.values();
        let sessions = sides.flat_map(|side| side.sessions.values());
        let names: HashSet<(String, String)> = sessions
            .flat_map(|kept| {
                let team = kept.session.team.iter();
                let named = team.flat_map(|team| &team.elsewhere);
                let named = named.chain(&kept.session.lead);
                named.map(|named| (kept.session.id.clone(), named.session.clone()))
            })
            .collect();
        self.keep_last_seen(&names);
        self.named.retain(|name, _| names.contains(name));
        let now = self.tick();
        for name in names {
            self.named.entry(name).or_insert(now);
        }
    }

    fn keep_last_seen(&mut self, names: &HashSet<(String, String)>) {
        let named: HashSet<&String> = names.iter().map(|(_, named)| named).collect();
        self.last_seen.retain(|id, _| named.contains(id));
        for side in self.machines.values() {
            let seen = side.sessions.iter().filter(|(id, _)| named.contains(id));
            let seen = seen.map(|(id, kept)| (id.clone(), kept.session.clone()));
            self.last_seen.extend(seen);
        }
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    fn side(&mut self, machine: &str) -> &mut Side {
        let now = self.tick();
        let side = self.machines.entry(machine.to_string()).or_default();
        side.now = now;
        side
    }

    fn kept(&mut self, place: &Place) -> Option<&mut Kept> {
        let side = self.machines.get_mut(&place.machine)?;
        side.sessions.get_mut(&place.session)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub place: Place,
    pub session: Session,
    pub is_online: bool,
    pub is_working: bool,
    pub is_new: bool,
    pub is_told_to_stop: bool,
    pub was_read: bool,
    pub last_end: Option<TurnEnd>,
    pub lost_hold: Option<String>,
    pub is_about_to_run: bool,
}

struct BeingOpened {
    no: u64,
    lead: String,
    machine: String,
    known: HashSet<String>,
}

pub(crate) struct Opening {
    live: Arc<LiveSessions>,
    no: u64,
    lead: String,
    pub machine: String,
}

impl Opening {
    pub(crate) fn begin(live: &Arc<LiveSessions>, lead: &str, machine: &str) -> Opening {
        let (lead, machine) = (lead.to_string(), machine.to_string());
        let mut now = live.lock();
        let no = now.tick();
        let known = now.side(&machine).sessions.keys().cloned().collect();
        now.opening.push(BeingOpened {
            no,
            lead: lead.clone(),
            machine: machine.clone(),
            known,
        });
        drop(now);
        Opening {
            live: live.clone(),
            no,
            lead,
            machine,
        }
    }

    pub(crate) fn done(self, worker: &str) {
        let mut live = self.live.lock();
        let of_same = |one: &&mut BeingOpened| one.lead == self.lead && one.machine == self.machine;
        for other in live.opening.iter_mut().filter(of_same) {
            other.known.insert(worker.to_string());
        }
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        self.live.change(|live| {
            live.opening.retain(|one| one.no != self.no);
            Change::OfTeams
        });
    }
}

#[derive(Default)]
pub struct LiveSessions {
    live: Mutex<Live>,
    changes: watch::Sender<u64>,
    team_changes: watch::Sender<u64>,
}

impl LiveSessions {
    fn lock(&self) -> MutexGuard<'_, Live> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut Live) -> Change) {
        let changed = {
            let mut live = self.lock();
            let changed = change(&mut live);
            if changed >= Change::Something {
                live.note_names();
            }
            changed
        };
        if changed >= Change::Something {
            self.changes.send_modify(|times| *times += 1);
        }
        if changed == Change::OfTeams {
            self.team_changes.send_modify(|times| *times += 1);
        }
    }

    pub fn all(&self) -> Vec<Seen> {
        let live = self.lock();
        let sides = live.machines.iter();
        sides
            .flat_map(|(machine, side)| {
                let kept = side.sessions.values();
                kept.map(move |kept| side.show(machine, kept))
            })
            .collect()
    }

    pub fn get(&self, place: &Place) -> Option<Seen> {
        let live = self.lock();
        let side = live.machines.get(&place.machine)?;
        let kept = side.sessions.get(&place.session)?;
        Some(side.show(&place.machine, kept))
    }

    pub(crate) fn machines(&self) -> Vec<String> {
        self.lock().machines.keys().cloned().collect()
    }

    pub fn is_online(&self, machine: &str) -> bool {
        let live = self.lock();
        live.machines
            .get(machine)
            .is_some_and(|side| side.is_online)
    }

    pub fn paused(&self, machine: &str, agent: &str) -> Option<Pause> {
        let live = self.lock();
        live.machines.get(machine)?.quotas.get(agent)?.paused
    }

    pub async fn wait_until(&self, holds: impl Fn(&LiveSessions) -> bool) {
        let mut changes = self.changes.subscribe();
        while !holds(self) {
            if changes.changed().await.is_err() {
                return;
            }
        }
    }

    pub(crate) fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    pub fn team_changes(&self) -> watch::Receiver<u64> {
        self.team_changes.subscribe()
    }

    pub(crate) fn look_again(&self) {
        self.team_changes.send_modify(|times| *times += 1);
    }

    pub fn is_whole(&self, machine: &str) -> bool {
        let live = self.lock();
        let side = live.machines.get(machine);
        side.is_some_and(|side| side.whole_since.is_some())
    }

    pub(crate) fn last_read(&self, machine: &str) -> Option<u64> {
        self.lock().machines.get(machine)?.whole_since
    }

    pub(crate) fn times_lost(&self, machine: &str) -> u64 {
        let live = self.lock();
        let side = live.machines.get(machine);
        side.map_or(0, |side| side.times_lost)
    }

    pub(crate) fn run_of(&self, machine: &str) -> String {
        let live = self.lock();
        let side = live.machines.get(machine);
        side.map(|side| side.run.clone()).unwrap_or_default()
    }

    pub(crate) fn turns_over(&self, session: &Place) -> Option<u64> {
        let mut live = self.lock();
        live.kept(session).map(|kept| kept.turns_over)
    }

    pub(crate) fn is_from_before(&self, lead: &Place, worker: &Place, no: i64) -> bool {
        let mut live = self.lock();
        let runs_since = live.kept(lead).map_or(0, |lead| lead.runs_since);
        let worker = live.kept(worker);
        worker.is_some_and(|worker| {
            no <= last_no(&worker.session) && worker.result_since < runs_since
        })
    }

    pub(crate) fn was_read_since_named(&self, by: &Place, named: &Place) -> Option<bool> {
        let live = self.lock();
        let read = live.machines.get(&named.machine)?.whole_since?;
        let name = (by.session.clone(), named.session.clone());
        live.named.get(&name).map(|since| read > *since)
    }

    pub(crate) fn is_being_opened(&self, lead: &Place, worker: &Place) -> bool {
        let live = self.lock();
        live.opening.iter().any(|one| {
            one.lead == lead.session
                && one.machine == worker.machine
                && !one.known.contains(&worker.session)
        })
    }

    pub(crate) fn is_opening_for(&self, lead: &str) -> bool {
        self.lock().opening.iter().any(|one| one.lead == lead)
    }

    pub(crate) fn mail_was_read(&self, by: &Place) {
        self.change(|live| {
            let Some(kept) = live.kept(by) else {
                return Change::Nothing;
            };
            let session = &kept.session;
            kept.is_about_to_run = session.state != SessionState::Ended && !session.turn_running;
            Change::Something
        });
    }

    pub(crate) fn now(&self) -> u64 {
        self.lock().tick()
    }

    pub(crate) fn was_read_after(&self, machine: &str, moment: u64) -> bool {
        let live = self.lock();
        let side = live.machines.get(machine);
        side.is_none_or(|side| side.whole_since.is_some_and(|read| read > moment))
    }

    pub(crate) fn last_seen(&self, session: &str) -> Option<Session> {
        self.lock().last_seen.get(session).cloned()
    }

    pub(crate) fn seed(&self, machine: &str, list: Listing) {
        self.change(|live| {
            let side = live.side(machine);
            if side.whole_since.is_some() {
                return Change::Nothing;
            }
            side.run = list.run;
            side.take_list(0, list.sessions);
            Change::OfTeams
        });
    }

    pub(crate) fn set_online(&self, machine: &str, is_online: bool) {
        self.change(|live| {
            let side = live.side(machine);
            if side.is_online == is_online {
                return Change::Nothing;
            }
            side.is_online = is_online;
            Change::OfTeams
        });
        if !is_online {
            self.not_whole(machine);
        }
    }

    pub(crate) fn not_whole(&self, machine: &str) {
        let mut live = self.lock();
        let side = live.side(machine);
        side.whole_since = None;
        side.times_lost += 1;
        side.reading = None;
        for kept in side.sessions.values_mut() {
            kept.last_end = None;
            kept.is_about_to_run = false;
        }
    }

    pub(crate) fn runs_as(&self, machine: &str, run: &str) {
        let mut live = self.lock();
        let side = live.side(machine);
        if side.run != run {
            side.run = run.to_string();
            side.seq = 0;
            side.quota_seq = 0;
            side.renamed.clear();
        }
    }

    pub(crate) fn forget(&self, machine: &str) {
        self.change(|live| match live.machines.remove(machine) {
            Some(_) => Change::OfTeams,
            None => Change::Nothing,
        });
    }

    pub(crate) fn begin_read(&self, machine: &str) -> u64 {
        let mut live = self.lock();
        let begun = live.tick();
        live.side(machine).reading = Some(Reading {
            begun,
            since: Vec::new(),
        });
        begun
    }

    pub(crate) fn finish_read(&self, machine: &str, begun: u64, list: Listing, quotas: Quotas) {
        self.change(|live| {
            let side = live.side(machine);
            let Some(reading) = side.reading.take_if(|reading| reading.begun == begun) else {
                return Change::Nothing;
            };
            side.run = list.run;
            side.seq = list.seq;
            side.quota_seq = quotas.seq;
            side.renamed.clear();
            side.quotas = quotas
                .agents
                .into_iter()
                .map(|quota| (quota.agent_id.clone(), quota))
                .collect();
            let without_team = side.lost_holds();
            side.take_list(begun, list.sessions);
            side.whole_since = Some(begun);
            side.was_read = true;
            for event in &reading.since {
                side.apply(event);
            }
            side.keep_lost_holds(without_team);
            Change::OfTeams
        });
    }

    pub(crate) fn event(&self, machine: &str, event: &Event) {
        self.change(|live| {
            let side = live.side(machine);
            if let Some(reading) = &mut side.reading {
                reading.since.push(event.clone());
            }
            side.apply(event)
        });
    }

    pub(crate) fn acted_on(&self, machine: &str, session: Session) {
        self.change(|live| {
            let at = live.tick();
            let side = live.side(machine);
            side.removed.remove(&session.id);
            let kept = side
                .sessions
                .entry(session.id.clone())
                .or_insert_with(|| Kept::new(session.clone(), at));
            kept.acted = Some(at);
            kept.set(session, at);
            Change::OfTeams
        });
    }

    pub(crate) fn opened(&self, machine: &str, session: Session) {
        let place = Place::new(machine, &session.id);
        self.acted_on(machine, session);
        self.change(|live| {
            let Some(kept) = live.kept(&place) else {
                return Change::Nothing;
            };
            kept.is_new = true;
            kept.look_at_marks();
            Change::Something
        });
    }

    pub(crate) fn removed(&self, place: &Place) {
        self.change(|live| {
            let at = live.tick();
            let side = live.side(&place.machine);
            side.removed.insert(place.session.clone(), at);
            match side.sessions.remove(&place.session) {
                Some(_) => Change::OfTeams,
                None => Change::Nothing,
            }
        });
    }

    pub(crate) fn report_read(&self, place: &Place, no: i64) {
        self.change(|live| {
            let now = live.tick();
            let Some(kept) = live.kept(place) else {
                return Change::Nothing;
            };
            let mut session = kept.session.clone();
            if let Some(report) = &mut session.report {
                report.read = report.read.max(no);
            }
            kept.set(session, now)
        });
    }

    pub(crate) fn forget_lost_hold(&self, place: &Place) {
        if let Some(kept) = self.lock().kept(place) {
            kept.lost_hold = None;
        }
    }

    pub(crate) fn hold_is_on_the_new_team(&self, place: &Place) {
        if let Some(kept) = self.lock().kept(place)
            && kept.session.team.is_some()
        {
            kept.lost_hold = None;
        }
    }

    pub(crate) fn told_to_stop(&self, place: &Place) {
        self.change(|live| {
            let Some(kept) = live.kept(place) else {
                return Change::Nothing;
            };
            kept.ordered = Some(Ordered {
                is_turn_over: !kept.session.turn_running,
                no: last_no(&kept.session),
            });
            Change::Something
        });
    }

    pub(crate) fn did_not_stop(&self, place: &Place) {
        self.change(|live| {
            let ordered = live.kept(place).and_then(|kept| kept.ordered.take());
            match ordered {
                Some(_) => Change::Something,
                None => Change::Nothing,
            }
        });
    }
}
