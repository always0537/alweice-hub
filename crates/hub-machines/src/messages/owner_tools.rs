use async_trait::async_trait;
use hub_live::tool::ToolOutcome;
use serde_json::Value;

#[async_trait]
pub trait OwnerTools: Send + Sync {
    async fn call(&self, session: &str, tool: &str, args: &Value) -> Option<ToolOutcome>;
}
