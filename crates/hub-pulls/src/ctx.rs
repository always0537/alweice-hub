use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hub_base::clock::Clock;
use serde_json::Value;

use crate::calls::{CallError, ServiceCalls};

const SAID_CHARS: usize = 300;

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
}

impl HostCtx {
    pub(crate) fn new(
        service: &'static str,
        calls: Arc<dyn ServiceCalls>,
        clock: Arc<dyn Clock>,
        memo: Memo,
    ) -> HostCtx {
        HostCtx {
            service,
            calls,
            clock,
            memo,
        }
    }

    pub fn now(&self) -> i64 {
        self.clock.now()
    }

    pub async fn call(&self, tool: &str, args: Value) -> Result<Value, CallError> {
        data_of(&self.calls.call(self.service, tool, args).await?)
    }

    pub async fn send(&self, path: &str, body: Option<Value>) -> Result<Value, CallError> {
        self.calls.send(self.service, path, body).await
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
        None => Err(CallError::Unknown),
    }
}

fn fit_to_show(text: &str) -> String {
    let spaced = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let shown = spaced.chars().filter(|c| !c.is_control());
    shown.take(SAID_CHARS).collect()
}

#[cfg(test)]
mod tests;
