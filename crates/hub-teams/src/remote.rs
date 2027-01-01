use std::time::Duration;

use async_trait::async_trait;
use axum::http::{Method, StatusCode};
use hub_machines::machines::forward::Launching;
use hub_machines::machines::{MachineView, Machines, Route};
use hub_machines::messages::{Asker, Asking, Unasked};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use ulid::Ulid;

use crate::act::{
    ActError, Agents, LeadAnswer, Listing, MailStatus, NewRun, NewWorker, Quotas, Report,
    RunStatus, RunTo, TeamMail, TeamSessions,
};
use crate::session::{HandedBy, Member, Session, Team};

pub(crate) const FEATURE: &str = hub_machines::hub::SESSION_TEAMS;
const RUNS: &str = hub_machines::hub::SCHEDULES;

#[derive(Debug, Clone, Copy)]
pub struct Waits {
    pub to_start: Duration,
    pub others: Duration,
}

impl Default for Waits {
    fn default() -> Waits {
        Waits {
            to_start: Duration::from_secs(60),
            others: Duration::from_secs(10),
        }
    }
}

pub(crate) struct RemoteSessions {
    asker: Asker,
    machines: Machines,
    id: String,
    waits: Waits,
}

fn asking(method: Method, path: String, body: Option<Value>) -> Asking {
    Asking {
        session: None,
        launching: None,
        method,
        path,
        body,
    }
}

fn of_session(session: &str, method: Method, rest: &str, body: Option<Value>) -> Asking {
    Asking {
        session: Some(session.to_string()),
        ..asking(method, format!("/api/sessions/{session}{rest}"), body)
    }
}

fn of_team(session: &str, method: Method, what: &str, body: Option<Value>) -> Asking {
    of_session(session, method, &format!("/team{what}"), body)
}

pub(crate) fn to_start_run(run: &NewRun) -> Asking {
    let session = match &run.to {
        RunTo::Session(session) => session.clone(),
        RunTo::New { .. } => run.id.to_string(),
    };
    let path = "/api/session-runs".to_string();
    Asking {
        session: Some(session),
        launching: Some(Launching::Start),
        ..asking(Method::POST, path, Some(json!(run)))
    }
}

pub(crate) fn of_run(id: Ulid, method: Method) -> Asking {
    asking(method, format!("/api/session-runs/{id}"), None)
}

fn read_answer(status: StatusCode, body: &[u8]) -> Result<Value, ActError> {
    let body: Value = serde_json::from_slice(body).unwrap_or_default();
    if status.is_success() {
        return Ok(body);
    }
    let error = &body["error"];
    Err(match (error["code"].as_str(), error["message"].as_str()) {
        (Some(code), Some(message)) => ActError::refused(code, message),
        _ => ActError::refused(
            "UNEXPECTED_ANSWER",
            format!("The session's machine answered {status}."),
        ),
    })
}

fn view(answer: &Value) -> Result<Session, ActError> {
    Session::read(answer).ok_or(ActError::Unknown)
}

fn as_told<T: DeserializeOwned>(answer: Value) -> Result<T, ActError> {
    serde_json::from_value(answer).map_err(|_| ActError::Unknown)
}

impl RemoteSessions {
    pub(crate) fn new(asker: Asker, machines: Machines, id: &str, waits: Waits) -> RemoteSessions {
        RemoteSessions {
            asker,
            machines,
            id: id.to_string(),
            waits,
        }
    }

    fn offline(&self) -> ActError {
        let view = self.machines.get(&self.id);
        ActError::Offline {
            machine: view.map_or_else(|| self.id.clone(), |view| view.name),
        }
    }

    fn in_reach(&self) -> Result<MachineView, ActError> {
        let view = self.machines.get(&self.id);
        match self.machines.route(&self.id) {
            Route::Up { .. } => view.ok_or_else(|| self.offline()),
            Route::Offline | Route::Incompatible => Err(self.offline()),
        }
    }

    async fn read_from(&self, path: &str) -> Result<Value, ActError> {
        self.in_reach()?;
        let text = self.machines.read_from(&self.id, path).await;
        let text = text.ok_or(ActError::Unknown)?;
        serde_json::from_str(&text).map_err(|_| ActError::Unknown)
    }

    async fn ask(&self, asking: Asking) -> Result<Value, ActError> {
        self.in_reach()?;
        let wait = match asking.launching {
            Some(Launching::Start) => self.waits.to_start,
            Some(Launching::TakeOver) | None => self.waits.others,
        };
        match self.asker.ask(&self.id, asking, wait).await {
            Ok((status, body)) => read_answer(status, &body),
            Err(Unasked::Offline) => Err(self.offline()),
            Err(Unasked::Unknown) => Err(ActError::Unknown),
        }
    }

    async fn ask_team(&self, asking: Asking) -> Result<Value, ActError> {
        self.ask_one_with(FEATURE, asking).await
    }

    async fn ask_one_with(&self, feature: &str, asking: Asking) -> Result<Value, ActError> {
        let machine = self.in_reach()?;
        if !machine.features.iter().any(|one| one == feature) {
            return Err(ActError::refused(
                "UPDATE_NEEDED",
                format!("Update Alweice Hub on {} first.", machine.name),
            ));
        }
        self.ask(asking).await
    }

    async fn tell_team(&self, session: &str, what: &str, body: Value) -> Result<(), ActError> {
        let asking = of_team(session, Method::POST, what, Some(body));
        self.ask_team(asking).await.map(|_| ())
    }
}

#[async_trait]
impl TeamSessions for RemoteSessions {
    async fn list(&self) -> Result<Listing, ActError> {
        let list = self.read_from("/api/sessions").await?;
        Listing::read(&list).ok_or(ActError::Unknown)
    }

    async fn quotas(&self) -> Result<Quotas, ActError> {
        let list = self.read_from("/api/quotas").await?;
        Quotas::read(&list).ok_or(ActError::Unknown)
    }

    async fn agents(&self) -> Result<Agents, ActError> {
        as_told(self.read_from("/api/agents").await?)
    }

    async fn create(&self, worker: NewWorker) -> Result<Session, ActError> {
        let path = "/api/team-sessions".to_string();
        let asking = Asking {
            session: Some(worker.id.to_string()),
            launching: Some(Launching::Start),
            ..asking(Method::POST, path, Some(json!(worker)))
        };
        view(&self.ask_team(asking).await?)
    }

    async fn set_lead(&self, session: &str, lead: Option<Member>) -> Result<Session, ActError> {
        let body = json!({ "lead": lead });
        let asking = of_team(session, Method::PUT, "/lead", Some(body));
        view(&self.ask_team(asking).await?)
    }

    async fn set_team(
        &self,
        session: &str,
        team: Option<Team>,
        was: Option<String>,
    ) -> Result<Session, ActError> {
        let body = json!({ "team": team, "was": was });
        let asking = of_team(session, Method::PUT, "", Some(body));
        view(&self.ask_team(asking).await?)
    }

    async fn report(&self, session: &str) -> Result<Report, ActError> {
        let asking = of_team(session, Method::GET, "/report", None);
        as_told(self.ask_team(asking).await?)
    }

    async fn read(&self, session: &str, no: i64) -> Result<(), ActError> {
        self.tell_team(session, "/read", json!({ "no": no })).await
    }

    async fn mail(&self, session: &str, mail: TeamMail) -> Result<MailStatus, ActError> {
        let asking = Asking {
            launching: mail.start.then_some(Launching::Start),
            ..of_team(session, Method::POST, "/mail", Some(json!(mail)))
        };
        as_told(self.ask_team(asking).await?)
    }

    async fn stop(&self, session: &str) -> Result<(), ActError> {
        self.tell_team(session, "/stop", json!({})).await
    }

    async fn end(&self, session: &str) -> Result<(), ActError> {
        self.tell_team(session, "/end", json!({})).await
    }

    async fn ask_user(
        &self,
        session: &str,
        request: &str,
        by: HandedBy,
        note: Option<String>,
    ) -> Result<(), ActError> {
        let body = json!({ "requestId": request, "by": by, "note": note });
        self.tell_team(session, "/ask-user", body).await
    }

    async fn answer(
        &self,
        session: &str,
        request: &str,
        answer: LeadAnswer,
    ) -> Result<(), ActError> {
        let mut body = match answer {
            LeadAnswer::Allow => json!({ "allow": true }),
            LeadAnswer::Answers(answers) => json!({ "answers": answers }),
            LeadAnswer::Refuse { reason, from } => json!({ "refuse": reason, "from": from }),
        };
        body["requestId"] = json!(request);
        self.tell_team(session, "/answer", body).await
    }

    async fn take_over(&self, session: &str) -> Result<Session, ActError> {
        let asking = Asking {
            launching: Some(Launching::TakeOver),
            ..of_session(session, Method::POST, "/take-over", Some(json!({})))
        };
        view(&self.ask(asking).await?)
    }

    async fn resume(&self, session: &str) -> Result<Session, ActError> {
        let asking = Asking {
            launching: Some(Launching::Start),
            ..of_session(session, Method::POST, "/resume", Some(json!({})))
        };
        view(&self.ask(asking).await?)
    }

    async fn remove(&self, session: &str) -> Result<(), ActError> {
        let asking = of_session(session, Method::DELETE, "", Some(json!({})));
        self.ask(asking).await.map(|_| ())
    }

    async fn remove_agent(&self, agent: &str) -> Result<(), ActError> {
        let asking = asking(
            Method::DELETE,
            format!("/api/agents/{agent}"),
            Some(json!({})),
        );
        self.ask(asking).await.map(|_| ())
    }

    async fn start_run(&self, run: NewRun) -> Result<RunStatus, ActError> {
        as_told(self.ask_one_with(RUNS, to_start_run(&run)).await?)
    }

    async fn run(&self, id: Ulid) -> Result<RunStatus, ActError> {
        as_told(self.ask_one_with(RUNS, of_run(id, Method::GET)).await?)
    }

    async fn forget_run(&self, id: Ulid) -> Result<(), ActError> {
        let asking = of_run(id, Method::DELETE);
        self.ask_one_with(RUNS, asking).await.map(|_| ())
    }
}
