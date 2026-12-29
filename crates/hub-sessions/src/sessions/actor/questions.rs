//! The questions the Hub itself asks in a session: whether the agent may use a tool. They are open
//! next to the agent's own requests and look the same to the user, but the agent is never told of
//! an answer to one: whoever asked is.

use std::sync::atomic::{AtomicU64, Ordering};

use hub_agent_base::session::{
    Request, RequestKind, RequestOption, RequestOutcome, SessionEvent, TurnEnd,
};
use serde_json::Value;
use tokio::sync::oneshot;

use super::{Actor, Asker, Command, Open};
use crate::sessions::Sessions;
use crate::sessions::live::Entry;

const ALLOW: &str = "allow";
const ALLOW_SESSION: &str = "allow_session";
const DENY: &str = "deny";

/// One call of a tool by an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallId(u64);

impl CallId {
    #[expect(clippy::new_without_default, reason = "each one is another")]
    pub fn new() -> CallId {
        static LAST: AtomicU64 = AtomicU64::new(0);
        CallId(LAST.fetch_add(1, Ordering::Relaxed))
    }
}

/// May the agent make this call?
#[derive(Debug, Clone, PartialEq)]
pub struct ToolQuestion {
    pub call: CallId,
    /// The name the agent calls the tool by.
    pub tool: String,
    /// What the user is shown of the tool.
    pub title: String,
    pub args: Value,
}

/// What came of a [`ToolQuestion`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answered {
    Once,
    /// This tool, for the rest of the session.
    Session,
    Denied,
    /// Nobody will answer it any more.
    Gone,
}

impl Answered {
    /// By the id of the option picked.
    pub(super) fn of(option: &str) -> Answered {
        match option {
            ALLOW => Answered::Once,
            ALLOW_SESSION => Answered::Session,
            _ => Answered::Denied,
        }
    }
}

pub(in crate::sessions) enum ToolCommand {
    /// Answered with what the user says; dropped when nobody will.
    Ask {
        question: ToolQuestion,
        reply: oneshot::Sender<Answered>,
    },
    /// The call no longer waits for an answer.
    Over(CallId),
}

/// A question of the Hub not answered yet.
pub(super) struct Question {
    call: CallId,
    reply: oneshot::Sender<Answered>,
}

/// Withdraws the question of a call when dropped, unless it was answered.
struct Withdraw<'a> {
    sessions: &'a Sessions,
    session: &'a str,
    call: CallId,
}

impl Drop for Withdraw<'_> {
    fn drop(&mut self) {
        if let Some(Entry::Running(handle)) = self.sessions.live().entries.get(self.session) {
            let over = ToolCommand::Over(self.call);
            let _ = handle.commands.send(Command::Tool(over));
        }
    }
}

impl Sessions {
    /// Asks the user in a session whether its agent may make a call, for as long as it takes.
    /// Dropping the future withdraws the question.
    pub async fn ask_user(&self, session: &str, question: ToolQuestion) -> Answered {
        let _withdraw = Withdraw {
            sessions: self,
            session,
            call: question.call,
        };
        let Some(handle) = self.settle(session).await else {
            return Answered::Gone;
        };
        let (reply, answer) = oneshot::channel();
        let ask = ToolCommand::Ask { question, reply };
        let _ = handle.commands.send(Command::Tool(ask));
        answer.await.unwrap_or(Answered::Gone)
    }
}

impl Actor {
    pub(super) fn on_tool(&mut self, command: ToolCommand) {
        match command {
            ToolCommand::Ask { question, reply } => self.ask(question, reply),
            ToolCommand::Over(call) => {
                let held = |open: &Open| matches!(&open.asker, Asker::Hub(q) if q.call == call);
                if let Some(index) = self.open.iter().position(held) {
                    self.close_question(index, RequestOutcome::Cancelled, None);
                }
            }
        }
    }

    fn ask(&mut self, question: ToolQuestion, reply: oneshot::Sender<Answered>) {
        self.questions += 1;
        let option = |id: &str, label: &str| RequestOption {
            id: id.to_string(),
            label: label.to_string(),
        };
        let request = Request {
            request_id: format!("hub-{}", self.questions),
            kind: RequestKind::Permission,
            title: question.title,
            body: Some(shown_args(&question.args)),
            options: vec![
                option(ALLOW, "Allow once"),
                option(ALLOW_SESSION, "Allow for this conversation"),
                option(DENY, "Deny"),
            ],
            questions: Vec::new(),
        };
        let event = SessionEvent::Request(request.clone());
        self.folder.push_event(&event);
        let call = question.call;
        self.open.push(Open {
            request,
            asker: Asker::Hub(Question { call, reply }),
        });
        self.forward(&event);
        self.update_state();
    }

    /// The user answered the Hub's question at `index`.
    pub(super) fn answer_question(&mut self, index: usize, answer: Answered, label: &str) {
        let label = Some(label.to_string());
        let asker = self.close_question(index, RequestOutcome::Answered, label);
        if let Asker::Hub(question) = asker {
            let _ = question.reply.send(answer);
        }
    }

    fn close_question(
        &mut self,
        index: usize,
        outcome: RequestOutcome,
        label: Option<String>,
    ) -> Asker {
        let open = self.open.remove(index);
        self.close(&open.request.request_id, outcome, label);
        self.update_state();
        open.asker
    }
}

impl Open {
    /// Whether it stays open when a turn ends as `end`. Not one of the agent's: a turn that ends
    /// leaves none (K128(2)). One of the Hub's may be for work in the background, which goes on.
    pub(super) fn outlives(&self, end: &TurnEnd, in_background: bool) -> bool {
        match self.asker {
            Asker::Agent { .. } => false,
            Asker::Hub(_) => in_background && *end != TurnEnd::Interrupted,
        }
    }
}

/// `args` as Markdown that shows them as they are, whatever is in them.
fn shown_args(args: &Value) -> String {
    let text = format!("{args:#}");
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(3.max(longest + 1));
    format!("{fence}json\n{text}\n{fence}")
}

#[cfg(test)]
mod tests;
