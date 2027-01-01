use std::sync::Arc;
use std::time::Duration;

use futures_util::future::join_all;
use hub_base::paths::MAX_TEXT;
use hub_live::tool::ToolOutcome;
use hub_machines::machines::datalink::LOCAL;
use hub_machines::messages::{REACH_WAIT, REQUEST_WAIT, Reached};
use serde_json::{Value, json};
use tokio::time::Instant;
use ulid::Ulid;

use crate::act::{ActError, Agents, LeadOfWorker, NewWorker, Task};
use crate::acting::Place;
use crate::hubs::Machine;
use crate::live::{Opening, Seen};
use crate::session::Session;
use crate::sight::Around;
use crate::state::Inner;

#[cfg(test)]
mod tests;

pub const TOOL_WAIT: Duration = REQUEST_WAIT.saturating_sub(Duration::from_secs(5));
const STARTS_REMEMBERED_FOR: Duration = Duration::from_secs(10 * 60);
const RESEND_FOR: Duration = STARTS_REMEMBERED_FOR.saturating_sub(Duration::from_secs(60));
pub(crate) const RESEND_AFTER: Duration = Duration::from_secs(1);

pub(crate) const MAY_BE_STARTING: &str =
    "It may still be starting. Check list_sessions before you try again.";
const STARTED: &str =
    "It has started. You will get a report when it stops; you do not need to check.";
pub const NOT_KNOWN: &str = "This session is not in the list of the Hub that runs its team.";
pub(crate) const LEAD_NOT_KNOWN: &str =
    "Your lead is not in the list of the Hub that runs your team.";
pub(crate) const TAKEN: &str = "Another Hub runs this team now.";

struct Order {
    task: String,
    agent: Option<String>,
    machine: Option<String>,
    folder: Option<String>,
    title: Option<String>,
    model: Option<String>,
}

pub fn text_of(args: &Value, key: &str) -> Result<Option<String>, String> {
    let text = match &args[key] {
        Value::Null => return Ok(None),
        Value::String(text) => text,
        _ => return Err(format!("\"{key}\" must be a string.")),
    };
    if text.len() > MAX_TEXT {
        return Err(format!("\"{key}\" is too long (64 KB at most)."));
    }
    Ok((!text.trim().is_empty()).then(|| text.clone()))
}

impl Order {
    fn read(args: &Value) -> Result<Order, String> {
        let task = text_of(args, "task")?;
        Ok(Order {
            task: task.ok_or("\"task\" must say what the worker is to do.")?,
            agent: text_of(args, "agent")?,
            machine: text_of(args, "machine")?,
            folder: text_of(args, "folder")?,
            title: text_of(args, "title")?,
            model: text_of(args, "model")?,
        })
    }
}

enum Found<T> {
    One(T),
    None,
    Many,
}

fn named<T>(all: impl IntoIterator<Item = T>, name: &str, name_of: fn(&T) -> &str) -> Found<T> {
    let wanted = name.trim().to_lowercase();
    let is_wanted = |one: &T| name_of(one).to_lowercase() == wanted;
    let mut all = all.into_iter().filter(is_wanted);
    match (all.next(), all.next()) {
        (None, _) => Found::None,
        (Some(one), None) => Found::One(one),
        (Some(_), Some(_)) => Found::Many,
    }
}

pub fn agent_id(known: Agents, name: Option<&str>, machine: &str) -> Result<String, String> {
    let names: Vec<&str> = known.agents.iter().map(|agent| &*agent.name).collect();
    if names.is_empty() {
        return Err(format!("{machine} has no agents."));
    }
    let names = names.join(", ");
    let Some(name) = name else {
        return known.default_agent_id.ok_or_else(|| {
            format!("{machine} has no default agent. Say which one of these: {names}.")
        });
    };
    match named(known.agents, name, |agent| &agent.name) {
        Found::One(agent) => Ok(agent.id),
        Found::None => Err(format!(
            "There is no agent named \"{name}\" on {machine}. It has: {names}."
        )),
        Found::Many => Err(format!(
            "More than one agent on {machine} is named \"{name}\". It has: {names}."
        )),
    }
}

fn still_connecting(machine: &Machine) -> String {
    format!(
        "Alweice Hub is still connecting to {}. Nothing was started. Try again in a minute.",
        machine.name
    )
}

pub fn offline(machine: &Machine) -> String {
    let machine = machine.name.clone();
    ActError::Offline { machine }.to_string()
}

struct Places<'a> {
    by: &'a Seen,
    lead: &'a Seen,
    leads_machine: Machine,
    machine: Machine,
    folder: String,
}

impl Inner {
    pub(crate) fn machines(&self) -> Vec<Machine> {
        let here = Machine {
            id: LOCAL.to_string(),
            name: self.own.machine.clone(),
            hub: Some(self.own.id.clone()),
            is_online: true,
            has_teams: true,
        };
        let mut machines = vec![here];
        machines.extend(self.hubs.machines());
        machines
    }

    pub(crate) fn machine(&self, id: &str) -> Result<Machine, String> {
        let mut machines = self.machines().into_iter();
        let machine = machines.find(|machine| machine.id == id);
        machine.ok_or_else(|| "The machine is no longer there.".to_string())
    }

    pub(crate) fn machine_named(&self, name: &str) -> Result<Machine, String> {
        let machines = self.machines();
        let names: Vec<&str> = machines.iter().map(|machine| &*machine.name).collect();
        let names = names.join(", ");
        match named(machines, name, |machine| &machine.name) {
            Found::One(machine) => Ok(machine),
            Found::None => Err(format!(
                "There is no machine named \"{name}\". There are: {names}."
            )),
            Found::Many => Err(format!(
                "More than one machine is named \"{name}\". There are: {names}."
            )),
        }
    }

    pub(crate) async fn create_worker(self: Arc<Self>, by: &str, args: &Value) -> ToolOutcome {
        let order = match Order::read(args) {
            Ok(order) => order,
            Err(why) => return ToolOutcome::Err(why),
        };
        let (this, by) = (self.clone(), by.to_string());
        let opening = tokio::spawn(async move {
            let mut closing = this.closing.clone();
            tokio::select! {
                opened = this.open(&by, order) => opened,
                _ = closing.wait_for(|closing| *closing) => Err(MAY_BE_STARTING.to_string()),
            }
        });
        match tokio::time::timeout(TOOL_WAIT, opening).await {
            Ok(Ok(Ok(id))) => {
                let session = json!({ "session": id });
                ToolOutcome::Ok(format!("{session}\n{STARTED}"))
            }
            Ok(Ok(Err(why))) => ToolOutcome::Err(why),
            Ok(Err(_)) | Err(_) => ToolOutcome::Err(MAY_BE_STARTING.to_string()),
        }
    }

    async fn open(&self, by: &str, order: Order) -> Result<String, String> {
        let around = self.around().await.map_err(|e| e.to_string())?;
        let needed = self.places(&around, by, &order)?;
        self.connect([&needed.leads_machine, &needed.machine])
            .await?;
        let around = self.around().await.map_err(|e| e.to_string())?;
        let Places {
            by,
            lead,
            leads_machine,
            machine,
            folder,
        } = self.places(&around, by, &order)?;
        for needed in [&leads_machine, &machine] {
            if !needed.is_online {
                return Err(offline(needed));
            }
            if !needed.has_teams || needed.hub.is_none() {
                return Err(format!("Update Alweice Hub on {} first.", needed.name));
            }
        }
        let agents = self.acting.agents(&machine.id).await;
        let agents = agents.map_err(|e| e.to_string())?;
        let everyone = self.changes.everyone();
        let new = NewWorker {
            id: Ulid::new(),
            agent_id: agent_id(agents, order.agent.as_deref(), &machine.name)?,
            cwd: folder,
            lead: LeadOfWorker {
                member: everyone.as_member(lead).ok_or(LEAD_NOT_KNOWN)?,
                agent: lead.session.agent_name.clone(),
            },
            task: Task {
                from: everyone.mail_from(by),
                text: order.task,
            },
            title: order.title,
            model: order.model,
        };
        let opening = Opening::begin(&self.live, &lead.session.id, &machine.id);
        let opened = self.open_for(&lead.place, &machine.id, new).await;
        match &opened {
            Ok(worker) => opening.done(worker),
            Err(_) => self.settle_later(&lead.place, opening),
        }
        opened
    }

    fn places<'a>(
        &self,
        around: &'a Around,
        by: &str,
        order: &Order,
    ) -> Result<Places<'a>, String> {
        let by = around.find(by).ok_or(NOT_KNOWN)?;
        let lead = self.lead_for(around, by)?;
        let leads_machine = self.machine(&lead.place.machine)?;
        let machine = match &order.machine {
            Some(name) => self.machine_named(name)?,
            None => self.machine(&by.place.machine)?,
        };
        let folder = match &order.folder {
            Some(folder) => folder.clone(),
            None if machine.id == by.place.machine => by.session.cwd.clone(),
            None => return Err(format!("Say which folder on {}.", machine.name)),
        };
        Ok(Places {
            by,
            lead,
            leads_machine,
            machine,
            folder,
        })
    }

    async fn connect(&self, machines: [&Machine; 2]) -> Result<(), String> {
        let offline = machines.into_iter().filter(|machine| !machine.is_online);
        let reaching = offline.map(async |machine| {
            let reached = self.reach(&machine.id, Some(REACH_WAIT)).await;
            (machine, reached)
        });
        let reached = join_all(reaching).await.into_iter();
        let mut still_trying = reached.filter(|(_, reached)| *reached == Reached::StillTrying);
        match still_trying.next() {
            Some((machine, _)) => Err(still_connecting(machine)),
            None => Ok(()),
        }
    }

    async fn open_for(
        &self,
        lead: &Place,
        machine: &str,
        new: NewWorker,
    ) -> Result<String, String> {
        let opened = self.start_worker(machine, new).await?;
        let worker = Place::new(machine, &opened.id);
        if let Err(why) = self.changes.take_in(lead, &worker).await {
            self.changes.undo(&worker).await;
            return Err(why);
        }
        Ok(opened.id)
    }

    fn lead_for<'a>(&self, around: &'a Around, by: &'a Seen) -> Result<&'a Seen, String> {
        let lead = match &by.session.lead {
            Some(lead) => around.find(&lead.session).ok_or(LEAD_NOT_KNOWN)?,
            None => by,
        };
        match self.changes.why_not_its_team(lead) {
            Some(_) => Err(TAKEN.to_string()),
            None => Ok(lead),
        }
    }

    async fn start_worker(&self, machine: &str, new: NewWorker) -> Result<Session, String> {
        let begun = Instant::now();
        let run = self.hubs.run_of(machine);
        let mut may_be_there = false;
        loop {
            match self.acting.create(machine, new.clone()).await {
                Ok(opened) => return Ok(opened),
                Err(ActError::Unknown) => may_be_there = true,
                Err(ActError::Offline { .. }) if may_be_there => {}
                Err(why) => return Err(why.to_string()),
            }
            let until = begun + RESEND_FOR;
            if run.is_none() || !self.is_back(machine, &run, until).await {
                return Err(MAY_BE_STARTING.to_string());
            }
        }
    }

    async fn is_back(&self, machine: &str, run: &Option<String>, until: Instant) -> bool {
        while Instant::now() < until {
            tokio::time::sleep(RESEND_AFTER).await;
            let now = self.hubs.run_of(machine);
            if now.is_some() {
                return now == *run;
            }
        }
        false
    }

    fn settle_later(&self, lead: &Place, opening: Opening) {
        let (changes, lead) = (self.changes.clone(), lead.clone());
        let mut closing = self.closing.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = changes.settle_after_failure(&lead, opening) => {}
                _ = closing.wait_for(|closing| *closing) => {}
            }
        });
    }
}
