use async_trait::async_trait;
use serde_json::Value;
use tokio::sync::watch;

#[async_trait]
pub trait ServiceCalls: Send + Sync {
    fn sign_in(&self, service: &str) -> Option<u64>;

    async fn call(&self, service: &str, tool: &str, args: Value) -> Result<Value, CallError>;

    async fn send(
        &self,
        service: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, CallError>;

    fn changed(&self) -> watch::Receiver<u64>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallError {
    NotConnected,
    Unreachable(String),
    Refused { status: Option<u16>, said: String },
    Unknown,
}
