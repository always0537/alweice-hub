use std::sync::{Arc, Weak};

use async_trait::async_trait;
use hub_agent::session::{Mail, MailKind};
use hub_base::error::{ApiError, internal};
use hub_base::log::Log;
use hub_sessions::sessions::{self, Caller, SessionError, SessionView, Sessions};
use hub_sessions::sessions_api::session_name;
use hub_teams::act::{
    ActError, Agents, LeadAnswer, Listing, MailStatus, NewRun, NewWorker, Quotas, Report,
    RunStatus, RunTo, TeamMail, TeamSessions,
};
use hub_teams::session::{HandedBy, Member, Session, Team};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use ulid::Ulid;

use crate::adapters::AgentParts;
use crate::agents::{AgentChanges, ChangeError};

pub(crate) struct SessionsHere {
    pub sessions: Weak<Sessions>,
    pub agents: Arc<AgentParts>,
    pub log: Log,
}

fn member(member: Member) -> sessions::TeamMember {
    sessions::TeamMember {
        session: member.session,
        hub: member.hub,
        title: member.title,
        machine: member.machine,
    }
}

fn team(team: Team) -> sessions::Team {
    sessions::Team {
        hub: team.hub,
        held: team.held,
        elsewhere: team.elsewhere.into_iter().map(member).collect(),
    }
}

fn lead_answer(answer: LeadAnswer) -> sessions::LeadAnswer {
    match answer {
        LeadAnswer::Allow => sessions::LeadAnswer::Allow,
        LeadAnswer::Answers(answers) => sessions::LeadAnswer::Answers(answers),
        LeadAnswer::Refuse { reason, .. } if reason.trim().is_empty() => {
            sessions::LeadAnswer::Refuse(None)
        }
        LeadAnswer::Refuse { reason, from } => sessions::LeadAnswer::Refuse(Some(Box::new(Mail {
            kind: Some(MailKind::Lead),
            ..Mail::new(from, reason)
        }))),
    }
}

fn run_to(to: RunTo) -> sessions::RunTo {
    match to {
        RunTo::Session(session) => sessions::RunTo::Session(session),
        RunTo::New {
            agent_id,
            cwd,
            model,
        } => sessions::RunTo::New {
            agent_id,
            cwd,
            model,
        },
    }
}

fn refused(e: ApiError) -> ActError {
    ActError::refused(e.code, e.message)
}

impl SessionsHere {
    fn sessions(&self) -> Result<Arc<Sessions>, ActError> {
        let sessions = self.sessions.upgrade();
        sessions.ok_or_else(|| self.error(SessionError::ShuttingDown))
    }

    async fn talking_to(&self, session: &str) -> Result<Arc<Sessions>, ActError> {
        let sessions = self.sessions()?;
        let may_talk = sessions.may_talk(session, &Caller::Here).await;
        may_talk.map_err(|e| self.error(e))?;
        Ok(sessions)
    }

    fn error(&self, e: SessionError) -> ActError {
        match e {
            SessionError::Internal(detail) => refused(internal(&self.log, "teams", detail)),
            other => ActError::refused(other.code(), other.to_string()),
        }
    }

    fn told<T, R>(&self, result: Result<T, SessionError>) -> Result<R, ActError>
    where
        T: Serialize,
        R: DeserializeOwned,
    {
        let told = result.map_err(|e| self.error(e))?;
        serde_json::from_value(json!(told))
            .map_err(|e| refused(internal(&self.log, "read what a session told", e)))
    }

    fn view(&self, result: Result<SessionView, SessionError>) -> Result<Session, ActError> {
        let view = result.map_err(|e| self.error(e))?;
        Session::read(&json!(view)).ok_or(ActError::Unknown)
    }

    fn done(&self, result: Result<(), SessionError>) -> Result<(), ActError> {
        result.map_err(|e| self.error(e))
    }
}

#[async_trait]
impl TeamSessions for SessionsHere {
    async fn list(&self) -> Result<Listing, ActError> {
        let sessions = self.sessions()?;
        let (views, seq) = sessions.list().await.map_err(|e| self.error(e))?;
        let list = json!({ "sessions": views, "seq": seq, "run": sessions.run() });
        Listing::read(&list).ok_or(ActError::Unknown)
    }

    async fn quotas(&self) -> Result<Quotas, ActError> {
        let (seq, quotas) = self.sessions()?.quota_views();
        Quotas::read(&json!({ "seq": seq, "quotas": quotas })).ok_or(ActError::Unknown)
    }

    async fn agents(&self) -> Result<Agents, ActError> {
        let agents = self.agents.agents();
        let agents = agents.ok_or_else(|| self.error(SessionError::ShuttingDown))?;
        let list = agents.listed().await;
        let list = list.map_err(|_| refused(ApiError::internal()))?;
        serde_json::from_value(list).map_err(|e| refused(internal(&self.log, "list agents", e)))
    }

    async fn create(&self, worker: NewWorker) -> Result<Session, ActError> {
        let title = worker.title.as_deref().map(session_name).transpose();
        let new = sessions::NewWorker {
            agent_id: worker.agent_id,
            cwd: worker.cwd,
            lead: member(worker.lead.member),
            lead_agent: worker.lead.agent,
            opened_by: worker.task.from,
            task: worker.task.text,
            title: title.map_err(refused)?,
            model: worker.model,
        };
        let sessions = self.sessions()?;
        let started = sessions.start_worker(worker.id, new, Caller::Here).await;
        self.view(started.map(|(view, _)| view))
    }

    async fn set_lead(&self, session: &str, lead: Option<Member>) -> Result<Session, ActError> {
        let sessions = self.talking_to(session).await?;
        self.view(sessions.set_lead(session, lead.map(member)).await)
    }

    async fn set_team(
        &self,
        session: &str,
        to: Option<Team>,
        was: Option<String>,
    ) -> Result<Session, ActError> {
        self.view(self.sessions()?.set_team(session, to.map(team), was).await)
    }

    async fn report(&self, session: &str) -> Result<Report, ActError> {
        let sessions = self.talking_to(session).await?;
        self.told(sessions.report(session).await)
    }

    async fn read(&self, session: &str, no: i64) -> Result<(), ActError> {
        let sessions = self.talking_to(session).await?;
        self.done(sessions.read_report(session, no).await)
    }

    async fn mail(&self, session: &str, mail: TeamMail) -> Result<MailStatus, ActError> {
        let sessions = self.talking_to(session).await?;
        let mail = sessions::TeamMail {
            id: mail.id,
            mail: mail.mail,
            wake: mail.wake,
            start: mail.start,
        };
        let (status, _) = sessions.team_mail(session, mail, Caller::Here).await;
        self.told(status)
    }

    async fn stop(&self, session: &str) -> Result<(), ActError> {
        let sessions = self.talking_to(session).await?;
        self.done(sessions.stop_for_lead(session).await)
    }

    async fn end(&self, session: &str) -> Result<(), ActError> {
        let sessions = self.talking_to(session).await?;
        self.done(sessions.end_for_lead(session).await)
    }

    async fn ask_user(
        &self,
        session: &str,
        request: &str,
        by: HandedBy,
        note: Option<String>,
    ) -> Result<(), ActError> {
        let by = match by {
            HandedBy::Lead => sessions::HandedBy::Lead,
            HandedBy::Hub => sessions::HandedBy::Hub,
        };
        let sessions = self.talking_to(session).await?;
        self.done(sessions.hand_to_user(session, request, by, note).await)
    }

    async fn answer(
        &self,
        session: &str,
        request: &str,
        answer: LeadAnswer,
    ) -> Result<(), ActError> {
        let sessions = self.talking_to(session).await?;
        let answered = sessions.answer_for_lead(session, request, lead_answer(answer));
        self.done(answered.await)
    }

    async fn take_over(&self, session: &str) -> Result<Session, ActError> {
        let taken = self.sessions()?.take_over(session, Caller::Here).await;
        self.view(taken.map(|(view, _)| view))
    }

    async fn resume(&self, session: &str) -> Result<Session, ActError> {
        self.view(self.sessions()?.resume(session, None).await)
    }

    async fn remove(&self, session: &str) -> Result<(), ActError> {
        self.done(self.sessions()?.delete(session).await)
    }

    async fn remove_agent(&self, agent: &str) -> Result<(), ActError> {
        match self.agents.removing(agent).await {
            Ok(()) => Ok(()),
            Err(ChangeError::Refused { code, message, .. }) => {
                Err(ActError::refused(code, message))
            }
            Err(ChangeError::Internal(detail)) => {
                Err(refused(internal(&self.log, "remove agent", detail)))
            }
        }
    }

    async fn start_run(&self, run: NewRun) -> Result<RunStatus, ActError> {
        let name = session_name(&run.schedule.name).map_err(refused)?;
        let new = sessions::NewRun {
            id: run.id,
            schedule: sessions::RunSchedule {
                id: run.schedule.id,
                name,
                machine: run.schedule.machine,
            },
            text: run.text,
            to: run_to(run.to),
        };
        let started = self.sessions()?.start_run(new, Caller::Here).await;
        self.told(started.run)
    }

    async fn run(&self, id: Ulid) -> Result<RunStatus, ActError> {
        self.told(self.sessions()?.run_status(&id.to_string()).await)
    }

    async fn forget_run(&self, id: Ulid) -> Result<(), ActError> {
        self.done(self.sessions()?.forget_run(&id.to_string()).await)
    }
}
