use std::sync::{Arc, OnceLock};

use hub_machines::machines::datalink::LOCAL;
use serde::{Deserialize, Serialize};

use crate::act::{
    ActError, Agents, LeadAnswer, MailStatus, NewWorker, Report, TeamMail, TeamSessions,
    check_texts,
};
use crate::follow::Follower;
use crate::hubs::Hubs;
use crate::live::LiveSessions;
use crate::session::{HandedBy, Member, Session, Team};

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Place {
    pub machine: String,
    #[serde(rename = "id")]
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
    hubs: Arc<dyn Hubs>,
    live: Arc<LiveSessions>,
    follower: Follower,
}

impl Acting {
    pub(crate) fn new(hubs: Arc<dyn Hubs>, live: Arc<LiveSessions>, follower: Follower) -> Acting {
        Acting {
            here: OnceLock::new(),
            hubs,
            live,
            follower,
        }
    }

    pub(crate) fn set_here(&self, here: Arc<dyn TeamSessions>) {
        let _ = self.here.set(here);
    }

    pub fn on(&self, machine: &str) -> Result<Arc<dyn TeamSessions>, ActError> {
        if machine != LOCAL {
            return Ok(self.hubs.on(machine));
        }
        let here = self.here.get().cloned();
        here.ok_or_else(|| ActError::refused("STARTING", "Alweice Hub is starting."))
    }

    fn see<T>(
        &self,
        machine: &str,
        done: Result<T, ActError>,
        see: impl FnOnce(&T),
    ) -> Result<T, ActError> {
        match &done {
            Ok(done) => {
                see(done);
                self.follower.read_again(machine);
            }
            Err(ActError::Unknown) => self.follower.read_again(machine),
            Err(_) => {}
        }
        done
    }

    fn see_session(
        &self,
        machine: &str,
        done: Result<Session, ActError>,
    ) -> Result<Session, ActError> {
        self.see(machine, done, |session| {
            self.live.acted_on(machine, session.clone());
        })
    }

    pub async fn agents(&self, machine: &str) -> Result<Agents, ActError> {
        self.on(machine)?.agents().await
    }

    pub async fn create(&self, machine: &str, worker: NewWorker) -> Result<Session, ActError> {
        check_texts(&worker)?;
        let opened = self.on(machine)?.create(worker).await;
        self.see(machine, opened, |session| {
            self.live.opened(machine, session.clone());
        })
    }

    pub async fn set_lead(&self, of: &Place, lead: Option<Member>) -> Result<Session, ActError> {
        check_texts(&lead)?;
        let side = self.on(&of.machine)?;
        self.see_session(&of.machine, side.set_lead(&of.session, lead).await)
    }

    pub async fn set_team(
        &self,
        of: &Place,
        team: Option<Team>,
        was: Option<String>,
    ) -> Result<Session, ActError> {
        check_texts(&team)?;
        let side = self.on(&of.machine)?;
        self.see_session(&of.machine, side.set_team(&of.session, team, was).await)
    }

    pub async fn report(&self, of: &Place) -> Result<Report, ActError> {
        self.on(&of.machine)?.report(&of.session).await
    }

    pub async fn read(&self, of: &Place, no: i64) -> Result<(), ActError> {
        self.on(&of.machine)?.read(&of.session, no).await?;
        self.live.report_read(of, no);
        Ok(())
    }

    pub async fn mail(&self, to: &Place, mail: TeamMail) -> Result<MailStatus, ActError> {
        check_texts(&mail)?;
        self.on(&to.machine)?.mail(&to.session, mail).await
    }

    pub async fn stop(&self, session: &Place) -> Result<(), ActError> {
        let side = self.on(&session.machine)?;
        self.live.told_to_stop(session);
        let stopped = side.stop(&session.session).await;
        stopped.inspect_err(|_| self.live.did_not_stop(session))
    }

    pub async fn end(&self, session: &Place) -> Result<(), ActError> {
        let side = self.on(&session.machine)?;
        self.live.told_to_stop(session);
        let ended = side.end(&session.session).await;
        ended.inspect_err(|_| self.live.did_not_stop(session))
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
        let side = self.on(&session.machine)?;
        self.see_session(&session.machine, side.take_over(&session.session).await)
    }

    pub async fn resume(&self, session: &Place) -> Result<Session, ActError> {
        let side = self.on(&session.machine)?;
        self.see_session(&session.machine, side.resume(&session.session).await)
    }

    pub async fn remove(&self, session: &Place) -> Result<(), ActError> {
        let side = self.on(&session.machine)?;
        let removed = side.remove(&session.session).await;
        self.see(&session.machine, removed, |()| self.live.removed(session))
    }

    pub async fn remove_agent(&self, machine: &str, agent: &str) -> Result<(), ActError> {
        let removed = self.on(machine)?.remove_agent(agent).await;
        self.see(machine, removed, |()| {})
    }
}
