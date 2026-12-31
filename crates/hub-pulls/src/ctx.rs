use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hub_base::clock::Clock;
use serde_json::Value;

use crate::calls::{CallError, ServiceCalls};
use crate::text::fit_to_show;

#[derive(Debug, Clone, Default)]
pub struct Memo(Arc<Mutex<HashMap<&'static str, Value>>>);

impl Memo {
    fn slots(&self) -> MutexGuard<'_, HashMap<&'static str, Value>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn get(&self, name: &str) -> Option<Value> {
        self.slots().get(name).cloned()
    }

    pub fn set(&self, name: &'static str, value: Value) {
        self.slots().insert(name, value);
    }
}

pub struct HostCtx {
    service: &'static str,
    calls: Arc<dyn ServiceCalls>,
    clock: Arc<dyn Clock>,
    pub memo: Memo,
    asked_too_often: AtomicBool,
}

impl HostCtx {
    pub(crate) fn new(
        service: &'static str,
        calls: Arc<dyn ServiceCalls>,
        clock: Arc<dyn Clock>,
        memo: Memo,
        is_paused: bool,
    ) -> HostCtx {
        HostCtx {
            service,
            calls,
            clock,
            memo,
            asked_too_often: AtomicBool::new(is_paused),
        }
    }

    pub fn now(&self) -> i64 {
        self.clock.now()
    }

    pub async fn call(&self, tool: &str, args: Value) -> Result<Value, CallError> {
        let call = self.calls.call(self.service, tool, args);
        self.unless_paused(async { data_of(&call.await?) }).await
    }

    pub async fn change(&self, tool: &str, args: Value) -> Result<(), CallError> {
        let call = self.calls.call(self.service, tool, args);
        let accepted = async {
            let result = call.await?;
            refusal_in(&result).map_or(Ok(()), Err)
        };
        self.unless_paused(accepted).await
    }

    pub async fn send(&self, path: &str, body: Option<Value>) -> Result<Value, CallError> {
        let send = self.calls.send(self.service, path, body);
        self.unless_paused(send).await
    }

    pub(crate) fn was_asked_too_often(&self) -> bool {
        self.asked_too_often.load(Ordering::SeqCst)
    }

    async fn unless_paused<T>(
        &self,
        ask: impl Future<Output = Result<T, CallError>>,
    ) -> Result<T, CallError> {
        if self.was_asked_too_often() {
            return Err(CallError::Refused {
                status: Some(429),
                said: String::new(),
            });
        }
        let answer = ask.await;
        if let Err(CallError::Refused {
            status: Some(429), ..
        }) = &answer
        {
            self.asked_too_often.store(true, Ordering::SeqCst);
        }
        answer
    }
}

fn text_of(result: &Value) -> &str {
    let mut parts = result["content"].as_array().into_iter().flatten();
    let text = parts.find_map(|part| part["text"].as_str());
    text.unwrap_or_default()
}

fn refusal_in(result: &Value) -> Option<CallError> {
    if result["isError"] != true {
        return None;
    }
    let text = text_of(result);
    let error: Value = serde_json::from_str(text).unwrap_or_default();
    let status = error["statusCode"].as_u64();
    Some(CallError::Refused {
        status: status.and_then(|status| status.try_into().ok()),
        said: fit_to_show(error["message"].as_str().unwrap_or(text)),
    })
}

fn data_of(result: &Value) -> Result<Value, CallError> {
    if let Some(refusal) = refusal_in(result) {
        return Err(refusal);
    }
    let mut answer: Value = serde_json::from_str(text_of(result)).unwrap_or_default();
    let data = answer.get_mut("data").map(Value::take);
    data.ok_or_else(|| CallError::Unreachable("the answer has no data".to_string()))
}

#[cfg(test)]
mod tests;
