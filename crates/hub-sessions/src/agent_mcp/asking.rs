//! One call of a tool of a [`ToolSource`], from the agent's request to its answer. When the source
//! says that the user has to be asked, they are, in the session of the agent. The source decides
//! again whenever something changes meanwhile: the question goes once it is no longer needed.
//!
//! An agent that gives up on a call sooner than the user may answer is told to go on without it
//! (ADR-72-1). The question stays, watched from here, and the agent gets a message in the end.

use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{oneshot, watch};
use tokio::time::Instant;

use hub_base::tool::{Asker, Called, Decision, ToolDef, ToolOutcome, ToolSource};

use crate::sessions::{Answered, CallId, Sessions, ToolQuestion};

const SAID_NO: &str = "The user said no.";
const WITHDRAWN: &str = "The question was withdrawn.";
const NOT_YET: &str = "The user has not answered yet, and was not told no. The question stays open. Do not call this tool again now: end your turn or do other work. You will get a message once the user has answered.";

/// What is left of the time an agent waits once the user may no longer answer: a call they allow
/// in the last moment, also one passed on to another machine, still has its time.
const FOR_THE_CALL: Duration = Duration::from_secs(75);

pub(super) struct ServiceCall<'a> {
    pub(super) source: &'a Arc<dyn ToolSource>,
    /// `None` once the core stops.
    pub(super) sessions: Option<Arc<Sessions>>,
    pub(super) asker: &'a Asker,
    pub(super) tool: &'a ToolDef,
    pub(super) args: Value,
    /// How long the agent waits; `None` for as long as it takes.
    pub(super) tool_wait: Option<Duration>,
}

/// How asking the user went.
enum Asked {
    Answered(Answered),
    /// The source would no longer ask.
    Decided,
    /// The time is over, and the question stays without the call.
    Kept,
}

impl ServiceCall<'_> {
    pub(super) async fn run(self) -> ToolOutcome {
        let until = self
            .tool_wait
            .map(|wait| Instant::now() + wait.saturating_sub(FOR_THE_CALL));
        let Some(sessions) = &self.sessions else {
            return self.run_unasked().await;
        };
        let call = CallId::new();
        let _over = sessions.over_when_dropped(&self.asker.session, call);
        let refused = |why: &str| ToolOutcome::Err(why.to_string());
        let (name, args) = (&self.tool.name, &self.args);
        let mut seen = Changes::new(self.source, sessions);
        let mut approved = None;
        loop {
            if approved.is_none() {
                // Before the source decides: a change after this is looked at while the user is
                // asked.
                seen.mark();
                let taken = sessions.take_allowed(&self.asker.session, call, name, args);
                approved = taken.await;
            }
            let made = self.source.call(self.asker, name, args.clone(), approved);
            if let Called::Done(outcome) = made.await {
                return outcome;
            }
            approved = match self.ask(sessions, call, until, &mut seen).await {
                Asked::Answered(Answered::Denied) => return refused(SAID_NO),
                Asked::Answered(Answered::Gone) => return refused(WITHDRAWN),
                Asked::Answered(answer) => answer.approved(),
                Asked::Decided => None,
                Asked::Kept => return ToolOutcome::Ok(NOT_YET.to_string()),
            };
        }
    }

    /// Nobody can be asked.
    async fn run_unasked(&self) -> ToolOutcome {
        let args = self.args.clone();
        let made = self.source.call(self.asker, &self.tool.name, args, None);
        match made.await {
            Called::Done(outcome) => outcome,
            Called::Ask => ToolOutcome::Err(WITHDRAWN.to_string()),
        }
    }

    async fn ask(
        &self,
        sessions: &Arc<Sessions>,
        call: CallId,
        until: Option<Instant>,
        seen: &mut Changes,
    ) -> Asked {
        let tool = self.tool;
        let shown = tool.title.as_ref().unwrap_or(&tool.name);
        let question = ToolQuestion {
            call,
            tool: tool.name.clone(),
            title: format!("{}: {shown}", tool.service),
            args: self.args.clone(),
        };
        let mut asking = pin!(sessions.ask_user(&self.asker.session, question));
        loop {
            let mut next = seen.clone();
            tokio::select! {
                biased;
                answer = &mut asking => return Asked::Answered(answer),
                () = reached(until) => break,
                decision = next.decision(self.source, self.asker, &tool.name) => match decision {
                    Decision::Go | Decision::Refused(_) => return Asked::Decided,
                    Decision::Ask | Decision::Unreachable => {}
                },
            }
            *seen = next;
        }
        let watch = Watch {
            source: self.source.clone(),
            sessions: sessions.clone(),
            asker: self.asker.clone(),
            tool: tool.name.clone(),
            call,
            seen: seen.clone(),
        };
        if watch.keep().await {
            Asked::Kept
        } else {
            // The question was there, so it has its answer.
            Asked::Answered(asking.await)
        }
    }
}

async fn reached(until: Option<Instant>) {
    match until {
        Some(until) => tokio::time::sleep_until(until).await,
        None => std::future::pending().await,
    }
}

/// A question kept after its call.
struct Watch {
    source: Arc<dyn ToolSource>,
    sessions: Arc<Sessions>,
    asker: Asker,
    tool: String,
    call: CallId,
    /// What had changed as the source last decided.
    seen: Changes,
}

impl Watch {
    /// Has the question kept and watches it from then on; `false` when it was answered. In a task
    /// of its own: a question that is kept is watched, also when the agent goes away right now.
    async fn keep(self) -> bool {
        let (sender, kept) = oneshot::channel();
        tokio::spawn(async move {
            let stop = self
                .sessions
                .keep_question(&self.asker.session, self.call)
                .await;
            let _ = sender.send(stop.is_some());
            if let Some(stop) = stop {
                self.run(stop).await;
            }
        });
        kept.await.unwrap_or(false)
    }

    async fn run(mut self, mut stop: oneshot::Receiver<()>) {
        let refused = loop {
            tokio::select! {
                biased;
                // Only ever ends by the sender being dropped.
                _ = &mut stop => return,
                decision = self.seen.decision(&self.source, &self.asker, &self.tool) => {
                    match decision {
                        Decision::Go => break None,
                        Decision::Refused(why) => break Some(why),
                        Decision::Ask | Decision::Unreachable => {}
                    }
                }
            }
        };
        self.sessions
            .decided(&self.asker.session, self.call, refused);
    }
}

/// What may change how the source decides, as far as it was looked at.
#[derive(Clone)]
struct Changes {
    source: watch::Receiver<u64>,
    owners: watch::Receiver<u64>,
}

impl Changes {
    fn new(source: &Arc<dyn ToolSource>, sessions: &Sessions) -> Changes {
        Changes {
            source: source.changed(),
            owners: sessions.taken_over(),
        }
    }

    fn mark(&mut self) {
        self.source.mark_unchanged();
        self.owners.mark_unchanged();
    }

    /// Waits for a change and has the source decide again.
    async fn decision(
        &mut self,
        source: &Arc<dyn ToolSource>,
        asker: &Asker,
        tool: &str,
    ) -> Decision {
        tokio::select! {
            () = change(&mut self.source) => {}
            () = change(&mut self.owners) => {}
        }
        source.decide(asker, tool).await
    }
}

/// Waits for another number than the last one seen.
async fn change(seen: &mut watch::Receiver<u64>) {
    if seen.changed().await.is_err() {
        // Nobody changes it any more.
        std::future::pending::<()>().await;
    }
}

#[cfg(test)]
mod tests;
