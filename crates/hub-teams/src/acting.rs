use std::sync::{Arc, OnceLock};

use hub_machines::machines::Machines;
use hub_machines::machines::datalink::LOCAL;
use hub_machines::messages::Asker;

use crate::act::{
    ActError, LeadAnswer, MailStatus, NewWorker, Report, TeamMail, TeamSessions, check_texts,
};
use crate::remote::RemoteSessions;
use crate::session::{HandedBy, Member, Session, Team};

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Place {
    pub machine: String,
    pub session: String,
}

impl Place {
    pub fn new(machine: &str, session: &str) -> Place {
        Place {
            machine: machine.to_string(),
            session: session.to_string(),
        }
    }
}

pub struct Acting {
    here: OnceLock<Arc<dyn TeamSessions>>,
    asker: Asker,
    machines: Machines,
}

impl Acting {
    pub(crate) fn new(asker: Asker, machines: Machines) -> Acting {
        Acting {
            here: OnceLock::new(),
            asker,
            machines,
        }
    }

    pub(crate) fn set_here(&self, here: Arc<dyn TeamSessions>) {
        let _ = self.here.set(here);
    }

    pub fn on(&self, machine: &str) -> Result<Arc<dyn TeamSessions>, ActError> {
        if machine != LOCAL {
            let (asker, machines) = (self.asker.clone(), self.machines.clone());
            return Ok(Arc::new(RemoteSessions::new(asker, machines, machine)));
        }
        let here = self.here.get().cloned();
        here.ok_or_else(|| ActError::refused("STARTING", "Alweice Hub is starting."))
    }

    pub async fn create(&self, machine: &str, worker: NewWorker) -> Result<Session, ActError> {
        check_texts(&worker)?;
        self.on(machine)?.create(worker).await
    }

    pub async fn set_lead(&self, of: &Place, lead: Option<Member>) -> Result<Session, ActError> {
        check_texts(&lead)?;
        self.on(&of.machine)?.set_lead(&of.session, lead).await
    }

    pub async fn set_team(
        &self,
        of: &Place,
        team: Option<Team>,
        was: Option<String>,
    ) -> Result<Session, ActError> {
        check_texts(&team)?;
        self.on(&of.machine)?.set_team(&of.session, team, was).await
    }

    pub async fn report(&self, of: &Place) -> Result<Report, ActError> {
        self.on(&of.machine)?.report(&of.session).await
    }

    pub async fn read(&self, of: &Place, no: i64) -> Result<(), ActError> {
        self.on(&of.machine)?.read(&of.session, no).await
    }

    pub async fn mail(&self, to: &Place, mail: TeamMail) -> Result<MailStatus, ActError> {
        check_texts(&mail)?;
        self.on(&to.machine)?.mail(&to.session, mail).await
    }

    pub async fn stop(&self, session: &Place) -> Result<(), ActError> {
        self.on(&session.machine)?.stop(&session.session).await
    }

    pub async fn end(&self, session: &Place) -> Result<(), ActError> {
        self.on(&session.machine)?.end(&session.session).await
    }

    pub async fn ask_user(
        &self,
        of: &Place,
        request: &str,
        by: HandedBy,
        note: Option<String>,
    ) -> Result<(), ActError> {
        check_texts(&note)?;
        let side = self.on(&of.machine)?;
        side.ask_user(&of.session, request, by, note).await
    }

    pub async fn answer(
        &self,
        of: &Place,
        request: &str,
        answer: LeadAnswer,
    ) -> Result<(), ActError> {
        check_texts(&answer)?;
        let side = self.on(&of.machine)?;
        side.answer(&of.session, request, answer).await
    }

    pub async fn take_over(&self, session: &Place) -> Result<Session, ActError> {
        self.on(&session.machine)?.take_over(&session.session).await
    }

    pub async fn resume(&self, session: &Place) -> Result<Session, ActError> {
        self.on(&session.machine)?.resume(&session.session).await
    }

    pub async fn remove(&self, session: &Place) -> Result<(), ActError> {
        self.on(&session.machine)?.remove(&session.session).await
    }

    pub async fn remove_agent(&self, machine: &str, agent: &str) -> Result<(), ActError> {
        self.on(machine)?.remove_agent(agent).await
    }
}
