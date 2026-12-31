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

    pub async fn send(&self, path: &str, body: Option<Value>) -> Result<Value, CallError> {
        let send = self.calls.send(self.service, path, body);
        self.unless_paused(send).await
    }

    pub(crate) fn was_asked_too_often(&self) -> bool {
        self.asked_too_often.load(Ordering::SeqCst)
    }

    async fn unless_paused(
        &self,
        ask: impl Future<Output = Result<Value, CallError>>,
    ) -> Result<Value, CallError> {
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

fn data_of(result: &Value) -> Result<Value, CallError> {
    let parts = result["content"].as_array().into_iter().flatten();
    let text = parts.filter_map(|part| part["text"].as_str()).next();
    let text = text.unwrap_or_default();
    let mut answer: Value = serde_json::from_str(text).unwrap_or_default();
    if result["isError"] == true {
        let status = answer["statusCode"].as_u64();
        return Err(CallError::Refused {
            status: status.and_then(|status| status.try_into().ok()),
            said: fit_to_show(answer["message"].as_str().unwrap_or(text)),
        });
    }
    match answer.get_mut("data") {
        Some(data) => Ok(data.take()),
        None => Err(CallError::Unreachable("the answer has no data".to_string())),
    }
}

#[cfg(test)]
mod tests;
