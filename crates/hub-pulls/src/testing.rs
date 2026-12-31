use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::calls::{CallError, ServiceCalls};
use crate::ctx::HostCtx;
use crate::hosts::{Details, GitHost, HostError, MergeHow, Merged};
use crate::pull::{Merge, Pull, PullId};

#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub service: String,
    pub what: String,
    pub args: Value,
}

pub struct Held(watch::Sender<bool>);

type Responder = Arc<dyn Fn(&Asked) -> Result<Value, CallError> + Send + Sync>;

impl Held {
    pub fn release(&self) {
        self.0.send_replace(true);
    }
}

#[derive(Default)]
struct State {
    sign_ins: HashMap<String, u64>,
    answers: HashMap<(String, String), Result<Value, CallError>>,
    responder: Option<Responder>,
    holds: Vec<(String, watch::Receiver<bool>)>,
    holds_of_all: Vec<(String, watch::Receiver<bool>)>,
    asked: Vec<Asked>,
}

#[derive(Clone, Default)]
pub struct FakeCalls {
    state: Arc<Mutex<State>>,
    changes: watch::Sender<u64>,
}

impl FakeCalls {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_sign_in(&self, service: &str, number: Option<u64>) {
        {
            let sign_ins = &mut self.state().sign_ins;
            match number {
                Some(number) => sign_ins.insert(service.to_string(), number),
                None => sign_ins.remove(service),
            };
        }
        self.tell_change();
    }

    pub fn tell_change(&self) {
        self.changes.send_modify(|changes| *changes += 1);
    }

    pub fn answer(&self, service: &str, tool: &str, data: Value) {
        self.set_answer(service, tool, Ok(answer_with(data)));
    }

    pub fn fail(&self, service: &str, what: &str, error: CallError) {
        self.set_answer(service, what, Err(error));
    }

    fn set_answer(&self, service: &str, what: &str, answer: Result<Value, CallError>) {
        let key = (service.to_string(), what.to_string());
        self.state().answers.insert(key, answer);
    }

    pub fn respond(
        &self,
        responder: impl Fn(&Asked) -> Result<Value, CallError> + Send + Sync + 'static,
    ) {
        self.state().responder = Some(Arc::new(responder));
    }

    pub fn hold_all(&self, what: &str) -> Held {
        let (sender, gate) = watch::channel(false);
        self.state().holds_of_all.push((what.to_string(), gate));
        Held(sender)
    }

    pub fn hold_next(&self, service: &str) -> Held {
        let (sender, gate) = watch::channel(false);
        self.state().holds.push((service.to_string(), gate));
        Held(sender)
    }

    pub fn asked(&self) -> Vec<Asked> {
        self.state().asked.clone()
    }

    async fn answered(&self, service: &str, what: &str, args: Value) -> Result<Value, CallError> {
        let asked = Asked {
            service: service.to_string(),
            what: what.to_string(),
            args,
        };
        let (answer, responder, gate) = {
            let mut state = self.state();
            state.asked.push(asked.clone());
            let key = (service.to_string(), what.to_string());
            let held = state.holds.iter().position(|(held, _)| held == service);
            let gate = held.map(|at| state.holds.remove(at).1).or_else(|| {
                let mut holds = state.holds_of_all.iter();
                let held = holds.find(|(held, _)| what.contains(held));
                held.map(|(_, gate)| gate.clone())
            });
            let answer = state.answers.get(&key).cloned();
            (answer, state.responder.clone(), gate)
        };
        if let Some(mut gate) = gate {
            let _ = gate.wait_for(|is_open| *is_open).await;
        }
        match (answer, responder) {
            (Some(answer), _) => answer,
            (None, Some(responder)) => responder(&asked),
            (None, None) => Err(refusal(404, "Nothing answers.")),
        }
    }
}

pub fn answer_with(data: Value) -> Value {
    let text = json!({ "data": data }).to_string();
    json!({ "content": [{ "type": "text", "text": text }], "isError": false })
}

pub fn refusal(status: u16, said: &str) -> CallError {
    CallError::Refused {
        status: Some(status),
        said: said.to_string(),
    }
}

#[async_trait]
impl ServiceCalls for FakeCalls {
    fn sign_in(&self, service: &str) -> Option<u64> {
        self.state().sign_ins.get(service).copied()
    }

    async fn call(&self, service: &str, tool: &str, args: Value) -> Result<Value, CallError> {
        self.answered(service, tool, args).await
    }

    async fn send(
        &self,
        service: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, CallError> {
        self.answered(service, path, body.unwrap_or_default()).await
    }

    fn changed(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }
}

pub struct FakeHost {
    id: &'static str,
    name: &'static str,
}

pub static ONE: FakeHost = FakeHost {
    id: "one",
    name: "One",
};
pub static TWO: FakeHost = FakeHost {
    id: "two",
    name: "Two",
};

pub const LIST: &str = "list";

pub fn listed(pulls: &[(u64, i64)]) -> Value {
    let pull = |(number, updated_at): &(u64, i64)| json!([number, updated_at]);
    pulls.iter().map(pull).collect()
}

impl FakeHost {
    pub fn pull(&self, number: u64, updated_at: i64) -> Pull {
        Pull {
            id: PullId {
                full_name: "acme/web-app".to_string(),
                number,
            },
            host: self.id,
            repo: "web-app".to_string(),
            number,
            title: format!("Change {number}"),
            author: "Ann".to_string(),
            url: None,
            updated_at,
            mine: false,
            head: None,
            merge: Merge::Yes,
            reasons: Vec::new(),
            said: None,
            build: None,
            can_approve: false,
            methods: Vec::new(),
            can_delete_branch: false,
            target: None,
            people: Vec::new(),
        }
    }
}

fn not_faked<T>() -> Result<T, HostError> {
    Err(HostError::Refused("The fake cannot do this.".to_string()))
}

#[async_trait]
impl GitHost for FakeHost {
    fn id(&self) -> &'static str {
        self.id
    }

    fn name(&self) -> &'static str {
        self.name
    }

    fn list_url_domain(&self) -> &'static str {
        "example.com"
    }

    async fn list(&self, at: &HostCtx, _before: &[Pull]) -> Result<Vec<Pull>, HostError> {
        let answer = at.call(LIST, json!({})).await;
        let answer = answer.map_err(HostError::of_reading)?;
        let pull = |row: &Value| Some(self.pull(row[0].as_u64()?, row[1].as_i64()?));
        let rows = answer.as_array().into_iter().flatten();
        Ok(rows.filter_map(pull).collect())
    }

    async fn one(&self, _at: &HostCtx, _id: &PullId) -> Result<Option<Pull>, HostError> {
        not_faked()
    }

    async fn details(&self, _at: &HostCtx, _pull: &Pull) -> Result<Details, HostError> {
        not_faked()
    }

    async fn merge(
        &self,
        _at: &HostCtx,
        _pull: &Pull,
        _how: MergeHow,
    ) -> Result<Merged, HostError> {
        not_faked()
    }

    async fn approve(&self, _at: &HostCtx, _pull: &Pull) -> Result<(), HostError> {
        not_faked()
    }
}
