use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{oneshot, watch};
use tokio::time::Instant;

use hub_live::tool::{Asker, Called, Decision, ToolDef, ToolOutcome, ToolSource};

use crate::sessions::{Answered, CallId, Sessions, ToolQuestion};

const SAID_NO: &str = "The user said no.";
const WITHDRAWN: &str = "The question was withdrawn.";
const NOT_YET: &str = "The user has not answered yet, and was not told no. The question stays open. Do not call this tool again now: end your turn or do other work. You will get a message once the user has answered.";

const FOR_THE_CALL: Duration = Duration::from_secs(75);

pub(super) struct ServiceCall<'a> {
    pub(super) source: &'a Arc<dyn ToolSource>,
    pub(super) sessions: Option<Arc<Sessions>>,
    pub(super) asker: &'a Asker,
    pub(super) tool: &'a ToolDef,
    pub(super) args: Value,
    pub(super) tool_wait: Option<Duration>,
}

enum Asked {
    Answered(Answered),
    Decided,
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

struct Watch {
    source: Arc<dyn ToolSource>,
    sessions: Arc<Sessions>,
    asker: Asker,
    tool: String,
    call: CallId,
    seen: Changes,
}

impl Watch {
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

async fn change(seen: &mut watch::Receiver<u64>) {
    if seen.changed().await.is_err() {
        std::future::pending::<()>().await;
    }
}

#[cfg(test)]
mod tests;
