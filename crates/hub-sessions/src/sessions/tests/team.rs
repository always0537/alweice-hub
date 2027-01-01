use std::sync::Arc;
use std::time::Duration;

use hub_agent_base::session::{Answer, Mail};
use hub_base::testing::part_env;
use hub_base::{BaseHooks, Db};
use serde_json::{Value, json};
use tokio::sync::watch;

use super::{Fixture, START};
use crate::quotas::{IDLE_EVERY, QuotaSettings};
use crate::sessions::live::tests::{ev, live, next, on_prompt, sync, turn_done};
use crate::sessions::{
    CallId, Caller, MailStatus, SessionError, SessionView, Sessions, Subscription, TeamMail,
    TeamMember, ToolQuestion,
};
use crate::{Deps, Hooks};

pub(crate) const COMPUTER: &str = "TEST-PC";

pub(crate) struct Rig {
    pub(crate) fx: Fixture,
    pub(crate) sessions: Arc<Sessions>,
    browsers: watch::Sender<usize>,
}

pub(crate) async fn wait_until(what: &str, check: impl AsyncFn() -> bool) {
    for _ in 0..10_000 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    panic!("timed out waiting for {what}");
}

pub(crate) async fn until_event(
    sub: &mut Subscription,
    pick: impl Fn(&Value) -> bool,
) -> Vec<Value> {
    let mut seen = Vec::new();
    loop {
        let event = next(sub).await;
        let done = pick(&event);
        seen.push(event);
        if done {
            return seen;
        }
    }
}

pub(crate) fn new_script(rest: Value) -> Value {
    live(json!({"agentSessionId": null}), rest)
}

pub(crate) fn answers_at_once() -> Value {
    new_script(on_prompt(json!([turn_done()])))
}

pub(crate) fn prompt_rules(rules: &[(&str, Value)]) -> Value {
    let rules: Vec<Value> = rules
        .iter()
        .map(|(text, steps)| json!({"match": text, "steps": steps}))
        .collect();
    json!({ "prompts": rules })
}

pub(crate) fn said(text: &str) -> Value {
    ev("text", json!({"messageId": text, "delta": text}))
}

pub(crate) fn turn_failed(message: &str) -> Value {
    ev("turn_ended", json!({"reason": "error", "message": message}))
}

pub(crate) fn nearly_full() -> Value {
    let window = json!({"id": "5h", "label": "5h", "usedBp": 9600, "resetsAt": START + 3600});
    let extra = json!({"available": true, "spendingUntil": null});
    ev("quota", json!({"windows": [window], "extra": extra}))
}

pub(crate) fn member(session: &str, title: &str) -> Value {
    json!({"session": session, "hub": "01HUBA", "title": title, "machine": "OFFICE-PC"})
}

pub(crate) fn peer(session: &str, title: &str) -> Value {
    json!({"session": session, "title": title, "agent": "Boss", "machine": "OFFICE-PC"})
}

pub(crate) fn report_mail(state: &str, text: &str) -> Value {
    report_mail_from("01WORKER", json!({ "state": state }), text)
}

pub(crate) fn report_mail_from(session: &str, report: Value, text: &str) -> Value {
    json!({"kind": "report", "from": peer(session, "Fix"), "report": report, "text": text})
}

pub(crate) fn plain_mail(session: &str, text: &str) -> Value {
    json!({"from": peer(session, "Fix"), "text": text})
}

pub(crate) fn mail_of(mail: &Value) -> Mail {
    serde_json::from_value(mail.clone()).unwrap()
}

fn opened(
    fx: &Fixture,
    browsers: &watch::Sender<usize>,
    change: impl FnOnce(Sessions) -> Sessions,
) -> Arc<Sessions> {
    let sessions = fx.open().with_computer_name(COMPUTER.to_string());
    let sessions = Arc::new(change(sessions));
    sessions.start_quotas(QuotaSettings {
        probe_dir: fx.data.join("quota-probe"),
        reader_override: Some(Arc::new(|_| Box::pin(std::future::pending()))),
        idle: IDLE_EVERY,
        browsers: browsers.subscribe(),
        #[cfg(feature = "test-hooks")]
        read_starts: None,
    });
    sessions
}

impl Rig {
    pub(crate) fn new() -> Rig {
        Rig::with(|sessions| sessions)
    }

    pub(crate) fn with(change: impl FnOnce(Sessions) -> Sessions) -> Rig {
        let fx = Fixture::new();
        fx.write_script(answers_at_once());
        let browsers = watch::Sender::new(0);
        let sessions = opened(&fx, &browsers, change);
        Rig {
            fx,
            sessions,
            browsers,
        }
    }

    pub(crate) fn write_script(&self, script: Value) {
        self.fx.write_script(script);
    }

    pub(crate) async fn create(&self, text: &str) -> String {
        self.fx.create(&self.sessions, text).await
    }

    pub(crate) async fn quiet(&self) -> String {
        self.create("").await
    }

    pub(crate) async fn worker(&self) -> String {
        let id = self.quiet().await;
        self.put_lead(&id, &member("01LEADA", "Ship v1"))
            .await
            .unwrap();
        id
    }

    pub(crate) async fn put_lead(
        &self,
        of: &str,
        lead: &Value,
    ) -> Result<SessionView, SessionError> {
        let lead: Option<TeamMember> = serde_json::from_value(lead.clone()).unwrap();
        self.sessions.set_lead(of, lead).await
    }

    pub(crate) async fn list(&self) -> Vec<Value> {
        let (views, _) = self.sessions.list().await.unwrap();
        views.iter().map(|view| json!(view)).collect()
    }

    pub(crate) async fn listed(&self, id: &str) -> Value {
        let mut all = self.list().await.into_iter();
        all.find(|session| session["id"] == id)
            .unwrap_or_else(|| panic!("{id} is not listed"))
    }

    pub(crate) async fn items(&self, id: &str) -> Value {
        json!(self.sessions.items(id).await.unwrap())
    }

    pub(crate) async fn users_items(&self, id: &str) -> Vec<Value> {
        let mut items = self.items(id).await["items"].take();
        let items = std::mem::take(items.as_array_mut().unwrap());
        items.into_iter().filter(|i| i["type"] == "user").collect()
    }

    pub(crate) async fn tell(&self, id: &str, text: &str) {
        self.sessions.prompt(id, text, &[]).await.unwrap();
    }

    pub(crate) async fn stop(&self, id: &str) {
        self.sessions.interrupt(id).await.unwrap();
    }

    pub(crate) async fn end(&self, id: &str) {
        self.sessions.end(id).await.unwrap();
        self.wait_ended(id).await;
    }

    pub(crate) async fn resume(&self, id: &str) {
        self.sessions.resume(id, None).await.unwrap();
    }

    pub(crate) async fn wait_ended(&self, id: &str) {
        wait_until("the end", async || {
            self.listed(id).await["state"] == "ended"
        })
        .await;
    }

    pub(crate) async fn wait_busy(&self, id: &str) {
        wait_until("the turn", async || {
            self.listed(id).await["turnRunning"] == true
        })
        .await;
    }

    pub(crate) async fn wait_idle(&self, id: &str) {
        wait_until("the end of the turn", async || {
            self.listed(id).await["turnRunning"] == false
        })
        .await;
        sync(&self.sessions, id).await;
    }

    pub(crate) async fn requests(&self, id: &str) -> Vec<String> {
        let view = self.sessions.items(id).await.unwrap();
        view.pending.into_iter().map(|r| r.request_id).collect()
    }

    pub(crate) async fn wait_request(&self, id: &str) -> String {
        wait_until("the request", async || !self.requests(id).await.is_empty()).await;
        self.requests(id).await.remove(0)
    }

    pub(crate) async fn answer(
        &self,
        id: &str,
        request: &str,
        option: &str,
    ) -> Result<(), SessionError> {
        let option_id = option.to_string();
        let answer = Answer::Option { option_id };
        self.sessions.answer(id, request, answer).await
    }

    pub(crate) async fn report(&self, id: &str) -> Value {
        json!(self.sessions.report(id).await.unwrap())
    }

    pub(crate) async fn wait_report(&self, id: &str, no: i64) -> Value {
        wait_until("the report", async || {
            self.listed(id).await["report"]["no"] == no
        })
        .await;
        self.report(id).await
    }

    pub(crate) async fn send_mail(&self, to: &str, id: &str, mail: &Value) -> Value {
        json!(self.post_mail(to, id, mail, true, false).await.unwrap())
    }

    pub(crate) async fn post_mail(
        &self,
        to: &str,
        id: &str,
        mail: &Value,
        wake: bool,
        start: bool,
    ) -> Result<MailStatus, SessionError> {
        let sent = TeamMail {
            id: id.to_string(),
            mail: mail_of(mail),
            wake,
            start,
        };
        self.sessions.team_mail(to, sent, Caller::Here).await.0
    }

    pub(crate) fn stored_mail(&self, id: &str) -> Vec<String> {
        let conn = self.fx.conn();
        let mut stmt = conn
            .prepare("SELECT id FROM team_mail WHERE session = ?1 ORDER BY seq")
            .unwrap();
        let ids = stmt.query_map([id], |r| r.get(0)).unwrap();
        ids.map(Result::unwrap).collect()
    }

    pub(crate) async fn write_resumable(&self, id: &str, mut script: Value) {
        let session = self.listed(id).await;
        let of_agent = session["agentSessionId"].as_str().unwrap();
        script["history"][of_agent] = json!({"items": [], "title": "", "updatedAt": null});
        self.write_script(script);
    }

    pub(crate) fn calls(&self) -> Vec<Value> {
        let calls = self.fx.driver.calls();
        calls.iter().map(|call| json!(call)).collect()
    }

    pub(crate) fn calls_named(&self, name: &str) -> Vec<Value> {
        let mut calls = self.calls();
        calls.retain(|call| call["call"] == name);
        calls
    }
}

impl Rig {
    pub(crate) async fn restart(&mut self) {
        let db = Db::new(self.fx.conn());
        let home = Some(self.fx.home.clone());
        let (mut env, _) = part_env(&self.fx.data, home, db, BaseHooks::default());
        env.clock = self.fx.clock.clone();
        let deps = Deps::for_test(&env).await;
        let part = crate::assemble(&env, deps, Hooks::default()).await;
        (part.unwrap().stop)().await;
        self.sessions = opened(&self.fx, &self.browsers, |sessions| sessions);
    }
}

impl Rig {
    pub(crate) async fn asked_by_the_hub(&self, id: &str) -> String {
        let call = CallId::new();
        let question = ToolQuestion {
            call,
            tool: "jira_edit".to_string(),
            title: "Jira: Edit issue".to_string(),
            args: json!({"issue": "A-1"}),
        };
        let (sessions, asker) = (self.sessions.clone(), id.to_string());
        let asking = tokio::spawn(async move { sessions.ask_user(&asker, question).await });
        let request = self.wait_request(id).await;
        let kept = self.sessions.keep_question(id, call).await.unwrap();
        asking.abort();
        tokio::spawn(kept);
        request
    }
}
