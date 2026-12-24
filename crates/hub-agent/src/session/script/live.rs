//! The live session a [`super::ScriptDriver`] starts: it hands out the steps the script gives
//! each command, in order. See the module documentation of `script`.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::time::Instant;

use super::{
    LiveScript, OptionalReply, Recorder, ReplyKind, ScriptCall, ScriptStep, SwitchScript,
    append_to_log, first_command_match, first_match, stop_task_rule,
};
use crate::session::command::text_of;
use crate::session::{
    Answer, DriverError, ExistingSession, HubCommand, ListReply, LiveSession, Reply, Request,
    RequestOutcome, SessionEvent, Trigger, TurnEnd,
};

type ReplySender = oneshot::Sender<Result<(), DriverError>>;
type ListSender = oneshot::Sender<Result<Vec<ExistingSession>, DriverError>>;

/// One thing waiting to be handed out by [`ScriptLive::next_event`].
pub(super) enum Step {
    Event(SessionEvent),
    /// The next step comes this long after this one is reached.
    Delay(Duration),
    /// Sends `result` to a [`Reply`], then hands out `event` when there is one.
    Reply {
        sender: ReplySender,
        result: Result<(), DriverError>,
        event: Option<SessionEvent>,
    },
    /// Sends `result` to a [`ListReply`].
    List {
        sender: ListSender,
        result: Result<Vec<ExistingSession>, DriverError>,
    },
}

/// A live session played from a script. Everything `next_event` works on is in its fields, so
/// a `next_event` cancelled part way loses nothing (K44).
pub(super) struct ScriptLive {
    script: PathBuf,
    recorder: Recorder,
    /// The `log` of the script as last read, for `kill`, which reads no script.
    log: Option<PathBuf>,
    agent_session_id: String,
    steps: VecDeque<Step>,
    /// When the delay at the front of `steps` is over, once `next_event` has reached it.
    delay_until: Option<Instant>,
    /// The requests handed out and not closed yet, oldest first.
    open_requests: Vec<Request>,
    /// Between a `turn_started` handed out and its `turn_ended`.
    turn_running: bool,
    /// The senders of replies the script never gives (`hang`); dropped when the session ends.
    hung: Vec<ReplySender>,
    hung_lists: Vec<ListSender>,
    /// `exited` was handed out.
    ended: bool,
}

impl ScriptLive {
    pub(super) fn new(
        script: PathBuf,
        recorder: Recorder,
        log: Option<PathBuf>,
        agent_session_id: String,
        steps: VecDeque<Step>,
    ) -> ScriptLive {
        ScriptLive {
            script,
            recorder,
            log,
            agent_session_id,
            steps,
            delay_until: None,
            open_requests: Vec::new(),
            turn_running: false,
            hung: Vec::new(),
            hung_lists: Vec::new(),
            ended: false,
        }
    }

    /// Records `call`, reads the script again, and appends `call` to its log.
    fn command(&mut self, call: ScriptCall) -> Result<LiveScript, DriverError> {
        let script = self.recorder.read(&self.script, call)?;
        self.log = script.log;
        Ok(script.live)
    }

    fn id(&self) -> String {
        self.agent_session_id.clone()
    }

    fn push_steps(&mut self, steps: Vec<ScriptStep>) {
        self.steps.extend(steps.into_iter().map(Step::from));
    }

    /// Drops the steps not handed out yet, and with them their reply senders.
    fn clear_steps(&mut self) {
        self.steps.clear();
        self.delay_until = None;
    }

    /// Ends the session at once with `exited`, dropping every reply still due.
    fn end_with(&mut self, reason: Option<String>) {
        self.clear_steps();
        self.hung.clear();
        self.hung_lists.clear();
        self.steps
            .push_back(Step::Event(SessionEvent::Exited { reason }));
    }

    /// A reply as the script says: a step that sends it (after `delay_ms`), or a sender kept and
    /// never used.
    fn queue_reply(
        &mut self,
        reply: ReplyKind,
        message: &str,
        delay_ms: u64,
        sender: ReplySender,
        event: Option<SessionEvent>,
    ) {
        let result = match reply {
            ReplyKind::Ok => Ok(()),
            ReplyKind::Reject => Err(DriverError::Rejected(message.to_string())),
            ReplyKind::Hang => {
                self.hung.push(sender);
                return;
            }
        };
        if delay_ms > 0 {
            self.steps
                .push_back(Step::Delay(Duration::from_millis(delay_ms)));
        }
        let event = if result.is_ok() { event } else { None };
        self.steps.push_back(Step::Reply {
            sender,
            result,
            event,
        });
    }

    async fn switch(
        &mut self,
        call: ScriptCall,
        pick: fn(LiveScript) -> SwitchScript,
        event: SessionEvent,
    ) -> Result<Reply, DriverError> {
        if self.ended {
            return Err(DriverError::Exited);
        }
        let script = pick(self.command(call)?);
        let (sender, receiver) = oneshot::channel();
        self.queue_reply(
            script.reply,
            &script.message,
            script.delay_ms,
            sender,
            Some(event),
        );
        Ok(receiver)
    }

    /// Notes what handing out `event` changes, and returns it.
    fn hand_out(&mut self, event: SessionEvent) -> SessionEvent {
        match &event {
            SessionEvent::Request(request) => {
                self.open_requests
                    .retain(|open| open.request_id != request.request_id);
                self.open_requests.push(request.clone());
            }
            SessionEvent::RequestClosed { request_id, .. } => {
                self.open_requests
                    .retain(|open| open.request_id != *request_id);
            }
            SessionEvent::TurnStarted {} => self.turn_running = true,
            SessionEvent::TurnEnded(_) => self.turn_running = false,
            SessionEvent::Exited { .. } => {
                self.ended = true;
                self.clear_steps();
                self.hung.clear();
                self.hung_lists.clear();
                self.open_requests.clear();
                self.turn_running = false;
            }
            _ => {}
        }
        event
    }
}

/// The label of an answer: the option's label; for questions, the labels picked for each
/// question (in the request's order) joined with `", "`, the questions joined with `"; "`.
/// An id the request does not offer stands for itself (answers are not checked here, K21).
fn answer_label(request: &Request, answer: &Answer) -> String {
    let label_of = |options: &[crate::session::RequestOption], id: &str| {
        options
            .iter()
            .find(|option| option.id == id)
            .map_or_else(|| id.to_string(), |option| option.label.clone())
    };
    match answer {
        Answer::Option { option_id } => label_of(&request.options, option_id),
        Answer::Answers { answers } => request
            .questions
            .iter()
            .filter_map(|question| {
                let picked = answers.get(&question.id)?;
                Some(
                    picked
                        .iter()
                        .map(|id| label_of(&question.options, id))
                        .collect::<Vec<_>>()
                        .join(", "),
                )
            })
            .collect::<Vec<_>>()
            .join("; "),
    }
}

#[async_trait::async_trait]
impl LiveSession for ScriptLive {
    fn agent_session_id(&self) -> &str {
        &self.agent_session_id
    }

    async fn next_event(&mut self) -> Option<SessionEvent> {
        loop {
            if self.ended {
                return None;
            }
            match self.steps.front() {
                // New steps only come with a command, never while this runs.
                None => std::future::pending::<()>().await,
                Some(Step::Delay(delay)) => {
                    let delay = *delay;
                    let until = *self
                        .delay_until
                        .get_or_insert_with(|| Instant::now() + delay);
                    tokio::time::sleep_until(until).await;
                    self.delay_until = None;
                    self.steps.pop_front();
                }
                Some(_) => match self.steps.pop_front() {
                    Some(Step::Event(event)) => return Some(self.hand_out(event)),
                    Some(Step::Reply {
                        sender,
                        result,
                        event,
                    }) => {
                        // The receiver may be gone; nobody waits then.
                        let _ = sender.send(result);
                        if let Some(event) = event {
                            return Some(self.hand_out(event));
                        }
                    }
                    Some(Step::List { sender, result }) => {
                        let _ = sender.send(result);
                    }
                    Some(Step::Delay(_)) | None => {}
                },
            }
        }
    }

    async fn prompt(&mut self, text: &str) -> Result<(), DriverError> {
        if self.ended {
            return Err(DriverError::Exited);
        }
        let script = self.command(ScriptCall::Prompt {
            agent_session_id: self.id(),
            text: text.to_string(),
        })?;
        self.steps
            .push_back(Step::Event(SessionEvent::TurnStarted {}));
        match first_match(script.prompts, text) {
            Some(steps) => self.push_steps(steps),
            None => self
                .steps
                .push_back(Step::Event(SessionEvent::TurnEnded(TurnEnd::Done))),
        }
        Ok(())
    }

    async fn run_command(&mut self, cmd: &HubCommand) -> Result<(), DriverError> {
        if self.ended {
            return Err(DriverError::Exited);
        }
        let script = self.command(ScriptCall::Command {
            agent_session_id: self.id(),
            name: cmd.name().to_string(),
            args: cmd.args().map(String::from),
        })?;
        let rule = first_command_match(script.commands, &text_of(cmd));
        if let Some(error) = rule.as_ref().and_then(|rule| rule.error.as_ref()) {
            return Err(error.to_driver_error());
        }
        let (first, last) = match cmd {
            HubCommand::Compact { .. } => (
                SessionEvent::CompactStarted {
                    trigger: Trigger::Manual,
                },
                SessionEvent::CompactEnded { ok: true },
            ),
        };
        self.steps
            .push_back(Step::Event(SessionEvent::TurnStarted {}));
        self.steps.push_back(Step::Event(first));
        match rule {
            Some(rule) => self.push_steps(rule.steps),
            None => {
                self.steps.push_back(Step::Event(last));
                self.steps
                    .push_back(Step::Event(SessionEvent::TurnEnded(TurnEnd::Done)));
            }
        }
        Ok(())
    }

    async fn interrupt(&mut self) -> Result<Reply, DriverError> {
        if self.ended {
            return Err(DriverError::Exited);
        }
        let script = self
            .command(ScriptCall::Interrupt {
                agent_session_id: self.id(),
            })?
            .interrupt;
        let (sender, receiver) = oneshot::channel();
        if script.reply == ReplyKind::Ok {
            // The steps not handed out yet are dropped; replies still due to other commands
            // are kept (without their delays), so those commands still get their answer, and so
            // is an `exited` that `close` or `kill` put, so the session still ends.
            self.steps.retain(|step| {
                matches!(
                    step,
                    Step::Reply { .. }
                        | Step::List { .. }
                        | Step::Event(SessionEvent::Exited { .. })
                )
            });
            self.delay_until = None;
        }
        self.queue_reply(script.reply, &script.message, script.delay_ms, sender, None);
        if script.reply == ReplyKind::Ok {
            for request in &self.open_requests {
                self.steps
                    .push_back(Step::Event(SessionEvent::RequestClosed {
                        request_id: request.request_id.clone(),
                        outcome: RequestOutcome::Cancelled,
                        label: None,
                    }));
            }
            self.push_steps(script.steps);
            if script.end_turn && self.turn_running {
                self.steps
                    .push_back(Step::Event(SessionEvent::TurnEnded(TurnEnd::Interrupted)));
            }
        }
        Ok(receiver)
    }

    async fn stop_task(&mut self, task_id: &str) -> Result<Reply, DriverError> {
        if self.ended {
            return Err(DriverError::Exited);
        }
        let script = self.command(ScriptCall::StopTask {
            agent_session_id: self.id(),
            task_id: task_id.to_string(),
        })?;
        let rule = stop_task_rule(script.stop_task, task_id);
        let (sender, receiver) = oneshot::channel();
        // Unlike an interrupt, the steps not handed out yet stay, and the reply comes after
        // them; the turn is left alone.
        self.queue_reply(rule.reply, &rule.message, rule.delay_ms, sender, None);
        if rule.reply == ReplyKind::Ok {
            self.push_steps(rule.steps);
        }
        Ok(receiver)
    }

    async fn answer(&mut self, request_id: &str, answer: Answer) -> Result<(), DriverError> {
        if self.ended {
            return Err(DriverError::Exited);
        }
        let script = self.command(ScriptCall::Answer {
            agent_session_id: self.id(),
            request_id: request_id.to_string(),
            answer: answer.clone(),
        })?;
        let Some(request) = self
            .open_requests
            .iter()
            .find(|open| open.request_id == request_id)
        else {
            return Err(DriverError::Protocol(format!("no request {request_id}")));
        };
        let label = answer_label(request, &answer);
        self.steps
            .push_back(Step::Event(SessionEvent::RequestClosed {
                request_id: request_id.to_string(),
                outcome: RequestOutcome::Answered,
                label: Some(label),
            }));
        let text = serde_json::to_string(&answer).unwrap_or_default();
        if let Some(steps) = first_match(script.answers, &text) {
            self.push_steps(steps);
        }
        Ok(())
    }

    async fn set_model(&mut self, model: &str) -> Result<Reply, DriverError> {
        let call = ScriptCall::SetModel {
            agent_session_id: self.id(),
            model: model.to_string(),
        };
        let event = SessionEvent::ModelChanged {
            model: model.to_string(),
        };
        self.switch(call, |script| script.set_model, event).await
    }

    async fn set_mode(&mut self, mode: &str) -> Result<Reply, DriverError> {
        let call = ScriptCall::SetMode {
            agent_session_id: self.id(),
            mode: mode.to_string(),
        };
        let event = SessionEvent::ModeChanged {
            mode: mode.to_string(),
        };
        self.switch(call, |script| script.set_mode, event).await
    }

    async fn rename(&mut self, title: &str) -> Result<Option<Reply>, DriverError> {
        if self.ended {
            return Err(DriverError::Exited);
        }
        let script = self
            .command(ScriptCall::LiveRename {
                agent_session_id: self.id(),
                title: title.to_string(),
            })?
            .rename;
        let reply = match script.reply {
            OptionalReply::NotSupported => return Ok(None),
            OptionalReply::Ok => ReplyKind::Ok,
            OptionalReply::Reject => ReplyKind::Reject,
            OptionalReply::Hang => ReplyKind::Hang,
        };
        let (sender, receiver) = oneshot::channel();
        // As with the agents, a rename that is `ok` hands out no event.
        self.queue_reply(reply, &script.message, script.delay_ms, sender, None);
        Ok(Some(receiver))
    }

    async fn list_existing(&mut self) -> Result<Option<ListReply>, DriverError> {
        if self.ended {
            return Err(DriverError::Exited);
        }
        let script = self
            .command(ScriptCall::LiveListExisting {
                agent_session_id: self.id(),
            })?
            .list_existing;
        let (sender, receiver) = oneshot::channel();
        let result = match script.reply {
            OptionalReply::NotSupported => return Ok(None),
            OptionalReply::Ok => Ok(script.existing),
            OptionalReply::Reject => Err(DriverError::Rejected(script.message)),
            OptionalReply::Hang => {
                self.hung_lists.push(sender);
                return Ok(Some(receiver));
            }
        };
        if script.delay_ms > 0 {
            self.steps
                .push_back(Step::Delay(Duration::from_millis(script.delay_ms)));
        }
        self.steps.push_back(Step::List { sender, result });
        Ok(Some(receiver))
    }

    async fn close(&mut self) {
        // A script that cannot be read ends the session, as by default.
        let exit = self
            .command(ScriptCall::Close {
                agent_session_id: self.id(),
            })
            .map_or(true, |script| script.close.exit);
        if exit && !self.ended {
            self.end_with(None);
        }
    }

    fn kill(&mut self) {
        let call = ScriptCall::Kill {
            agent_session_id: self.id(),
        };
        self.recorder.record(call.clone());
        append_to_log(self.log.as_deref(), &call);
        if !self.ended {
            self.end_with(Some("terminated".to_string()));
        }
    }
}
