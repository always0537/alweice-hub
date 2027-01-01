use std::sync::Weak;

use async_trait::async_trait;
use hub_live::tool::ToolOutcome;
use hub_machines::messages::OwnerTools;
use serde_json::Value;

use crate::state::Inner;

pub(crate) struct ScheduleTools(pub Weak<Inner>);

#[async_trait]
impl OwnerTools for ScheduleTools {
    async fn call(&self, _session: &str, _tool: &str, _args: &Value) -> Option<ToolOutcome> {
        None
    }
}
