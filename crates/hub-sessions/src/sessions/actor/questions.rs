//! The questions the Hub itself asks in a session: whether the agent may use a tool. They are open
//! next to the agent's own requests and look the same to the user, but the agent is never told of
//! an answer to one: whoever asked is.
//!
//! A call that cannot wait any longer has its question kept (ADR-72-1): no call holds it then, and
//! the agent gets a message once it is answered. What the user allowed waits for the agent to make
//! the same call again. All of it is the actor's, one step at a time, so an answer is used once.

use std::sync::atomic::{AtomicU64, Ordering};

use hub_agent_base::session::{
    OptionRole, Request, RequestKind, RequestOption, RequestOutcome, SessionEvent, TurnEnd,
};
use hub_base::tool::Approved;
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

    pub(crate) fn approved(self) -> Option<Approved> {
        match self {
            Answered::Once => Some(Approved::Once),
            Answered::Session => Some(Approved::Session),
            Answered::Denied | Answered::Gone => None,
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
    /// The call is about to be made: answers what the user allowed for it before.
    Take {
        call: CallId,
        tool: String,
        args: Value,
        reply: oneshot::Sender<Option<Approved>>,
    },
    /// Leaves the question of a call open without it. Answers `None` when the call has no open
    /// question, as it was answered, else what ends once somebody else has to do with it.
    Keep {
        call: CallId,
        reply: oneshot::Sender<Option<oneshot::Receiver<()>>>,
    },
    /// The question kept for a call is no longer needed: the call would be made now, or be
    /// refused for this reason.
    Decided {
        call: CallId,
        refused: Option<String>,
    },
}

/// A question of the Hub not answered yet.
pub(super) struct Question {
    tool: String,
    args: Value,
    holder: Holder,
    /// The same calls made again while it was kept, which have not asked yet.
    again: Vec<CallId>,
}

enum Holder {
    /// It waits for the answer.
    Call(CallId, oneshot::Sender<Answered>),
    /// It was kept for this call. Dropping the sender tells whoever watches it to stop.
    Kept(CallId, #[expect(dead_code)] oneshot::Sender<()>),
}

impl Question {
    fn is_held_by(&self, call: CallId) -> bool {
        matches!(self.holder, Holder::Call(by, _) if by == call)
    }

    fn is_kept(&self) -> bool {
        matches!(self.holder, Holder::Kept(..))
    }
}

/// The answer to a kept question, until a call uses it.
pub(super) struct Unused {
    tool: String,
    args: Value,
    answer: Answered,
    /// The same calls that were being made as the answer came. A no is only for one of these.
    calls: Vec<CallId>,
}

impl Unused {
    fn is_for(&self, tool: &str, args: &Value) -> bool {
        self.tool == tool && self.args == *args
    }
}

/// Withdraws the question of a call when dropped, unless it was answered or kept.
pub(crate) struct CallOver<'a> {
    sessions: &'a Sessions,
    session: &'a str,
    call: CallId,
}

impl Drop for CallOver<'_> {
    fn drop(&mut self) {
        let over = ToolCommand::Over(self.call);
        self.sessions.tell_actor(self.session, over);
    }
}

impl Sessions {
    fn tell_actor(&self, session: &str, command: ToolCommand) {
        if let Some(Entry::Running(handle)) = self.live().entries.get(session) {
            let _ = handle.commands.send(Command::Tool(command));
        }
    }

    pub(crate) fn over_when_dropped<'a>(&'a self, session: &'a str, call: CallId) -> CallOver<'a> {
        CallOver {
            sessions: self,
            session,
            call,
        }
    }

    /// Sends the command to the session's actor, once its start is over; `None` when it does not
    /// run any more.
    async fn ask_actor<T>(
        &self,
        session: &str,
        command: impl FnOnce(oneshot::Sender<T>) -> ToolCommand,
    ) -> Option<T> {
        let handle = self.settle(session).await?;
        let (reply, answer) = oneshot::channel();
        let command = Command::Tool(command(reply));
        handle.commands.send(command).ok()?;
        answer.await.ok()
    }

    /// Takes what the user allowed for this call when it was made before.
    pub(crate) async fn take_allowed(
        &self,
        session: &str,
        call: CallId,
        tool: &str,
        args: &Value,
    ) -> Option<Approved> {
        let (tool, args) = (tool.to_string(), args.clone());
        let take = |reply| ToolCommand::Take {
            call,
            tool,
            args,
            reply,
        };
        self.ask_actor(session, take).await?
    }

    /// Leaves the call's question open without it; `None` when it has none open, as it was
    /// answered. Whoever watches the question then does so until the receiver is done.
    pub(crate) async fn keep_question(
        &self,
        session: &str,
        call: CallId,
    ) -> Option<oneshot::Receiver<()>> {
        let keep = |reply| ToolCommand::Keep { call, reply };
        self.ask_actor(session, keep).await?
    }

    /// Withdraws the question kept for `call`, as the call would now be made, or `refused`.
    pub(crate) fn decided(&self, session: &str, call: CallId, refused: Option<String>) {
        self.tell_actor(session, ToolCommand::Decided { call, refused });
    }

    /// Asks the user in a session whether its agent may make a call, for as long as it takes.
    /// Dropping the future withdraws the question.
    pub async fn ask_user(&self, session: &str, question: ToolQuestion) -> Answered {
        let _over = self.over_when_dropped(session, question.call);
        let ask = |reply| ToolCommand::Ask { question, reply };
        let answer = self.ask_actor(session, ask).await;
        answer.unwrap_or(Answered::Gone)
    }
}

impl Actor {
    pub(super) fn on_tool(&mut self, command: ToolCommand) {
        match command {
            ToolCommand::Ask { question, reply } => self.ask(question, reply),
            ToolCommand::Over(call) => self.call_over(call),
            ToolCommand::Take {
                call,
                tool,
                args,
                reply,
            } => {
                let _ = reply.send(self.take(call, &tool, &args));
            }
            ToolCommand::Keep { call, reply } => {
                let _ = reply.send(self.keep(call));
            }
            ToolCommand::Decided { call, refused } => {
                let kept = |q: &Question| matches!(q.holder, Holder::Kept(by, _) if by == call);
                if let Some(index) = self.question(kept) {
                    let question = self.close_question(index, RequestOutcome::Cancelled, None);
                    match refused {
                        None => self.say_allowed(&question.tool),
                        Some(why) => self.say_not(&why, &question.tool),
                    }
                }
            }
        }
    }

    /// Where the first of the Hub's questions that is so is in `open`.
    fn question(&self, is_so: impl Fn(&Question) -> bool) -> Option<usize> {
        let mut open = self.open.iter();
        open.position(|open| matches!(&open.asker, Asker::Hub(question) if is_so(question)))
    }

    fn question_at(&mut self, index: Option<usize>) -> Option<&mut Question> {
        match &mut self.open[index?].asker {
            Asker::Hub(question) => Some(question),
            Asker::Agent { .. } => None,
        }
    }

    fn call_over(&mut self, call: CallId) {
        if let Some(index) = self.question(|q| q.is_held_by(call)) {
            self.close_question(index, RequestOutcome::Cancelled, None);
        }
        for open in &mut self.open {
            if let Asker::Hub(question) = &mut open.asker {
                question.again.retain(|again| *again != call);
            }
        }
        for unused in &mut self.unused {
            unused.calls.retain(|again| *again != call);
        }
        self.unused
            .retain(|unused| unused.answer != Answered::Denied || !unused.calls.is_empty());
    }

    fn take(&mut self, call: CallId, tool: &str, args: &Value) -> Option<Approved> {
        let allowed = self.unused.iter().enumerate().find_map(|(index, unused)| {
            let approved = unused
                .answer
                .approved()
                .filter(|_| unused.is_for(tool, args));
            approved.map(|approved| (index, approved))
        });
        if let Some((index, approved)) = allowed {
            self.unused.remove(index);
            return Some(approved);
        }
        let kept = self.question(|q| q.is_kept() && q.tool == tool && q.args == *args);
        if let Some(question) = self.question_at(kept) {
            question.again.push(call);
        }
        None
    }

    fn keep(&mut self, call: CallId) -> Option<oneshot::Receiver<()>> {
        let held = self.question(|q| q.is_held_by(call));
        let question = self.question_at(held)?;
        let (watched, watch) = oneshot::channel();
        question.holder = Holder::Kept(call, watched);
        Some(watch)
    }

    fn ask(&mut self, question: ToolQuestion, reply: oneshot::Sender<Answered>) {
        let ToolQuestion {
            call,
            tool,
            title,
            args,
        } = question;
        // The user may have answered since the call was made.
        let answered = self.unused.iter().position(|unused| {
            let counts = unused.answer != Answered::Denied || unused.calls.contains(&call);
            counts && unused.is_for(&tool, &args)
        });
        if let Some(index) = answered {
            let _ = reply.send(self.unused.remove(index).answer);
            return;
        }
        let kept = self.question(|q| q.is_kept() && q.tool == tool && q.args == args);
        if let Some(question) = self.question_at(kept) {
            question.holder = Holder::Call(call, reply);
            question.again.retain(|again| *again != call);
            return;
        }
        self.questions += 1;
        let option = |id: &str, label: &str, role| RequestOption {
            id: id.to_string(),
            label: label.to_string(),
            role,
        };
        let request = Request {
            request_id: format!("hub-{}", self.questions),
            kind: RequestKind::Permission,
            title,
            body: Some(shown_args(&args)),
            options: vec![
                option(ALLOW, "Allow once", Some(OptionRole::Once)),
                option(
                    ALLOW_SESSION,
                    "Allow for this conversation",
                    Some(OptionRole::Always),
                ),
                option(DENY, "Deny", None),
            ],
            questions: Vec::new(),
        };
        let event = SessionEvent::Request(request.clone());
        self.folder.push_event(&event);
        self.open.push(Open {
            request,
            asker: Asker::Hub(Question {
                tool,
                args,
                holder: Holder::Call(call, reply),
                again: Vec::new(),
            }),
        });
        self.forward(&event);
        self.update_state();
    }

    /// The user answered the Hub's question at `index`.
    pub(super) fn answer_question(&mut self, index: usize, answer: Answered, label: &str) {
        let label = Some(label.to_string());
        let question = self.close_question(index, RequestOutcome::Answered, label);
        let Question {
            tool,
            args,
            holder,
            again: calls,
        } = question;
        if let Holder::Call(_, reply) = holder {
            let _ = reply.send(answer);
            return;
        }
        match answer.approved() {
            Some(_) => self.say_allowed(&tool),
            None => self.say_not("The user answered: no.", &tool),
        }
        if answer.approved().is_some() || !calls.is_empty() {
            self.unused.push(Unused {
                tool,
                args,
                answer,
                calls,
            });
        }
    }

    fn say_allowed(&self, tool: &str) {
        self.say(format!(
            "The user answered: allowed. If you have not called {tool} again since you asked, \
             call it now with exactly the same arguments."
        ));
    }

    fn say_not(&self, why: &str, tool: &str) {
        self.say(format!("{why} Do not call {tool} for this."));
    }

    /// Gives the agent a message, the way one the user types goes: an agent whose work is held back
    /// does not get it.
    fn say(&self, text: String) {
        let (sessions, id) = (self.sessions.clone(), self.id.clone());
        // Not from here: it comes back as a command.
        tokio::spawn(async move {
            let text = format!("[Alweice Hub] {text}");
            if let Err(e) = sessions.prompt(&id, &text, &[]).await {
                let what = "the answer to a question about a tool was not given to the agent";
                sessions.log.error(&format!("Session {id}: {what}: {e}"));
            }
        });
    }

    /// Another Hub decides about the session's calls from now on: what was allowed was not asked
    /// by it.
    pub(super) fn forget_allowed(&mut self) {
        self.unused
            .retain(|unused| unused.answer == Answered::Denied);
        self.sessions.taken_over.send_modify(|times| *times += 1);
    }

    fn close_question(
        &mut self,
        index: usize,
        outcome: RequestOutcome,
        label: Option<String>,
    ) -> Question {
        let open = self.open.remove(index);
        self.close(&open.request.request_id, outcome, label);
        self.update_state();
        match open.asker {
            Asker::Hub(question) => question,
            Asker::Agent { .. } => unreachable!("not a question of the Hub"),
        }
    }
}

impl Open {
    /// Whether it stays open when a turn ends as `end`. Not one of the agent's: a turn that ends
    /// leaves none (K128(2)). One of the Hub's may be for work in the background, which goes on;
    /// a kept one is there for the turns to come.
    pub(super) fn outlives(&self, end: &TurnEnd, in_background: bool) -> bool {
        match &self.asker {
            Asker::Agent { .. } => false,
            Asker::Hub(question) => {
                *end != TurnEnd::Interrupted && (in_background || question.is_kept())
            }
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
