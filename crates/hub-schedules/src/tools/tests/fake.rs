use async_trait::async_trait;
use hub_teams::act::{
    ActError, Agents, LeadAnswer, Listing, MailStatus, NewRun, NewWorker, Quotas, Report,
    RunStatus, TeamMail, TeamSessions,
};
use hub_teams::session::{HandedBy, Member, Session, Team};
use serde_json::{Value, json};
use ulid::Ulid;

pub(crate) struct Here {
    pub sessions: Vec<Value>,
    pub agents: Value,
}

pub(crate) fn session(id: &str, lead: Option<&str>) -> Value {
    let lead = lead.map(|lead| json!({"session": lead, "hub": "H", "title": "T", "machine": "M"}));
    json!({"id": id, "agentId": "A1", "agentName": "Work", "title": id, "cwd": "/srv",
           "updatedAt": 1, "state": "ended", "turnRunning": false, "background": [],
           "owner": null, "lead": lead, "team": null, "report": null, "asks": []})
}

pub(crate) fn agents(names: &[(&str, &str)], default: Option<&str>) -> Value {
    let agent = |(id, name): &(&str, &str)| json!({"id": id, "name": name, "kindName": "CLI", "status": "ok"});
    let agents: Vec<Value> = names.iter().map(agent).collect();
    json!({"agents": agents, "defaultAgentId": default})
}

fn not_faked<T>() -> Result<T, ActError> {
    Err(ActError::refused("NOT_FAKED", "The fake cannot do this."))
}

#[async_trait]
impl TeamSessions for Here {
    async fn list(&self) -> Result<Listing, ActError> {
        let list = json!({"sessions": self.sessions, "seq": 0, "run": "r1"});
        Listing::read(&list).ok_or(ActError::Unknown)
    }

    async fn quotas(&self) -> Result<Quotas, ActError> {
        Ok(Quotas::default())
    }

    async fn agents(&self) -> Result<Agents, ActError> {
        serde_json::from_value(self.agents.clone()).map_err(|_| ActError::Unknown)
    }

    async fn create(&self, _worker: NewWorker) -> Result<Session, ActError> {
        not_faked()
    }

    async fn set_lead(&self, _session: &str, _lead: Option<Member>) -> Result<Session, ActError> {
        not_faked()
    }

    async fn set_team(
        &self,
        _session: &str,
        _team: Option<Team>,
        _was: Option<String>,
    ) -> Result<Session, ActError> {
        not_faked()
    }

    async fn report(&self, _session: &str) -> Result<Report, ActError> {
        not_faked()
    }

    async fn read(&self, _session: &str, _no: i64) -> Result<(), ActError> {
        not_faked()
    }

    async fn mail(&self, _session: &str, _mail: TeamMail) -> Result<MailStatus, ActError> {
        not_faked()
    }

    async fn stop(&self, _session: &str) -> Result<(), ActError> {
        not_faked()
    }

    async fn end(&self, _session: &str) -> Result<(), ActError> {
        not_faked()
    }

    async fn ask_user(
        &self,
        _session: &str,
        _request: &str,
        _by: HandedBy,
        _note: Option<String>,
    ) -> Result<(), ActError> {
        not_faked()
    }

    async fn answer(
        &self,
        _session: &str,
        _request: &str,
        _answer: LeadAnswer,
    ) -> Result<(), ActError> {
        not_faked()
    }

    async fn take_over(&self, _session: &str) -> Result<Session, ActError> {
        not_faked()
    }

    async fn resume(&self, _session: &str) -> Result<Session, ActError> {
        not_faked()
    }

    async fn remove(&self, _session: &str) -> Result<(), ActError> {
        not_faked()
    }

    async fn remove_agent(&self, _agent: &str) -> Result<(), ActError> {
        not_faked()
    }

    async fn start_run(&self, _run: NewRun) -> Result<RunStatus, ActError> {
        not_faked()
    }

    async fn run(&self, _run: Ulid) -> Result<RunStatus, ActError> {
        not_faked()
    }

    async fn forget_run(&self, _run: Ulid) -> Result<(), ActError> {
        not_faked()
    }
}
