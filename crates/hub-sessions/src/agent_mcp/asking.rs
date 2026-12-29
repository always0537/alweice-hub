//! One call of a tool of a [`ToolSource`], from the agent's request to its answer. When the source
//! says that the user has to be asked, they are, in the session of the agent. The source decides
//! again whenever something changes meanwhile: the question goes once it is no longer needed.

use std::pin::pin;
use std::sync::Arc;

use serde_json::Value;
use tokio::sync::watch;

use hub_base::tool::{Approved, Called, Decision, ToolDef, ToolOutcome, ToolSource};

use crate::sessions::{Answered, CallId, Sessions, ToolQuestion};

const SAID_NO: &str = "The user said no.";
const WITHDRAWN: &str = "The question was withdrawn.";

pub(super) struct ServiceCall<'a> {
    pub(super) source: &'a Arc<dyn ToolSource>,
    /// `None` once the core stops.
    pub(super) sessions: Option<Arc<Sessions>>,
    pub(super) session: &'a str,
    pub(super) tool: &'a ToolDef,
    pub(super) args: Value,
}

impl ServiceCall<'_> {
    pub(super) async fn run(self) -> ToolOutcome {
        let refused = |why: &str| ToolOutcome::Err(why.to_string());
        let mut seen = self.source.changed();
        let mut approved = None;
        loop {
            if approved.is_none() {
                // Before the source decides: a change after this is looked at while the user is
                // asked.
                seen.mark_unchanged();
            }
            let (name, args) = (&self.tool.name, self.args.clone());
            let call = self.source.call(self.session, name, args, approved);
            if let Called::Done(outcome) = call.await {
                return outcome;
            }
            approved = match self.ask(&mut seen).await {
                Some(Answered::Once) => Some(Approved::Once),
                Some(Answered::Session) => Some(Approved::Session),
                Some(Answered::Denied) => return refused(SAID_NO),
                Some(Answered::Gone) => return refused(WITHDRAWN),
                None => None,
            };
        }
    }

    /// Asks the user; `None` when the source would no longer ask.
    async fn ask(&self, seen: &mut watch::Receiver<u64>) -> Option<Answered> {
        let Some(sessions) = &self.sessions else {
            return Some(Answered::Gone);
        };
        let tool = self.tool;
        let shown = tool.title.as_ref().unwrap_or(&tool.name);
        let question = ToolQuestion {
            call: CallId::new(),
            tool: tool.name.clone(),
            title: format!("{}: {shown}", tool.service),
            args: self.args.clone(),
        };
        let mut asking = pin!(sessions.ask_user(self.session, question));
        loop {
            let decided = async {
                change(seen).await;
                self.source.decide(self.session, &tool.name).await
            };
            tokio::select! {
                biased;
                answer = &mut asking => return Some(answer),
                decision = decided => match decision {
                    Decision::Go | Decision::Refused(_) => return None,
                    Decision::Ask | Decision::Unreachable => {}
                },
            }
        }
    }
}

/// Waits for another number than the last one seen.
async fn change(seen: &mut watch::Receiver<u64>) {
    if seen.changed().await.is_err() {
        // The source is gone: nothing changes any more.
        std::future::pending::<()>().await;
    }
}

#[cfg(test)]
mod tests;
