//! The live session a [`super::ScriptDriver`] starts: it hands out the steps the script gives
//! each command, in order. See the module documentation of `script`.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::time::Instant;

use super::{
    LiveScript, OnInterrupt, OptionalReply, ReadAt, Recorder, ReplyKind, ScriptCall, ScriptPicture,
    ScriptStep, SwitchScript, add_prompt_rule, append_to_log, first_match, first_refusing_match,
    stop_task_rule,
};
use crate::session::command::text_of;
use crate::session::{
    Answer, Choice, DriverError, ExistingSession, HubCommand, ListReply, LiveSession, Prompt,
    REPLIED, Reply, Request, RequestOutcome, SessionEvent, Trigger, TurnEnd,
};

type ReplySender = oneshot::Sender<Result<(), DriverError>>;
type ListSender = oneshot::Sender<Result<Vec<ExistingSession>, DriverError>>;

/// One thing waiting to be handed out by [`ScriptLive::next_event`].
pub(super) enum Step {
    Event(SessionEvent),
    /// The next step comes this long after this one is reached; once reached it is an `Until`.
    Delay(Duration),
    Until(Instant),
    /// Sends `result` to a [`Reply`], then hands out `event` when there is one.
    Reply {
        sender: ReplySender,
        result: Result<(), DriverError>,
        event: Option<SessionEvent>,
    },
    List {
        sender: ListSender,
        result: Result<Vec<ExistingSession>, DriverError>,
    },
    /// Hands out `prompt_taken` for the oldest unread `ReadAt::Step` prompt, whichever that is by
    /// then, so prompts are read in the order they were added wherever these stand.
    Take,
    /// Hands out `prompt_taken` for every unread prompt in turn. With `now` (`send_now`) also the
    /// `ReadAt::Never` ones, and without the steps of their rules. With `opens` the first one
    /// started the turn.
    ReadAll {
        now: bool,
        opens: bool,
    },
    /// Hands out `prompt_taken` for every deferred prompt.
    ReadDeferred,
    /// Closes a request for `send_now`, if it is still open.
    CloseRequest {
        request_id: String,
        outcome: RequestOutcome,
        label: Option<String>,
    },
}

impl Step {
    fn is_wait(&self) -> bool {
        matches!(self, Step::Delay(_) | Step::Until(_))
    }

    fn is_turn_start(&self) -> bool {
        matches!(self, Step::Event(SessionEvent::TurnStarted {}))
    }

    /// Comes right after the `turn_started` of a turn the Hub started, before anything the agent
    /// does: the deferred prompts, or the start of a Hub command's compaction.
    fn follows_turn_start(&self) -> bool {
        matches!(
            self,
            Step::ReadDeferred
                | Step::Event(SessionEvent::CompactStarted {
                    trigger: Trigger::Manual
                })
        )
    }

    /// Kept when the steps not handed out yet are dropped, so the command it answers still gets
    /// its answer (now without its delay).
    fn is_answer(&self) -> bool {
        matches!(self, Step::Reply { .. } | Step::List { .. })
    }
}

/// A prompt given with `add_prompt` that was not read yet.
struct Unread {
    prompt_id: String,
    read: ReadAt,
    turn_delay: Duration,
    steps: Vec<Step>,
    /// It was due in a turn another prompt started, whose steps end that turn: a `turn_ended`
    /// in its own is left out.
    joined: bool,
    /// An interrupt took it back; the event that says so is among the steps.
    leaving: bool,
}

/// A live session played from a script. Everything `next_event` works on is in its fields, so
/// a `next_event` cancelled part way loses nothing (K44).
pub(super) struct ScriptLive {
    script: PathBuf,
    recorder: Recorder,
    /// The `log` of the script as last read, for `kill`, which reads no script.
    log: Option<PathBuf>,
    agent_session_id: String,
    can_send_now: bool,
    /// The efforts last handed out.
    efforts: Vec<Choice>,
    steps: VecDeque<Step>,
    /// The prompts not read yet, oldest first.
    unread: Vec<Unread>,
    /// The ids of the prompts an interrupt deferred, for the next turn a prompt starts.
    deferred: Vec<String>,
    /// The requests handed out and not closed yet, oldest first.
    open_requests: Vec<Request>,
    /// The ids of the open requests whose `request_closed` an answer or an interrupt has put
    /// among the steps.
    closing: Vec<String>,
    /// Between a `turn_started` handed out and its `turn_ended`.
    turn_running: bool,
    /// Between a `compact_started` handed out and its `compact_ended`.
    compacting: bool,
    /// An interrupt put a `turn_ended` that is not handed out yet: this turn reads nothing more.
    stopping: bool,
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
        can_send_now: bool,
        steps: VecDeque<Step>,
    ) -> ScriptLive {
        ScriptLive {
            script,
            recorder,
            log,
            agent_session_id,
            can_send_now,
            efforts: Vec::new(),
            steps,
            unread: Vec::new(),
            deferred: Vec::new(),
            open_requests: Vec::new(),
            closing: Vec::new(),
            turn_running: false,
            compacting: false,
            stopping: false,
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

    /// `close` or `kill` was called: nothing comes any more but `exited`.
    fn ending(&self) -> bool {
        matches!(
            self.steps.front(),
            Some(Step::Event(SessionEvent::Exited { .. }))
        )
    }

    /// Whether the agent cannot read a prompt now, though a turn runs.
    fn blocked(&self) -> bool {
        !self.open_requests.is_empty() || self.compacting
    }

    /// Where the `turn_started` of the next turn the Hub started is, by a prompt or a command.
    /// One that is a step of the script is a turn the agent starts by itself: until it starts
    /// there is no turn.
    fn turn_due(&self) -> Option<usize> {
        (0..self.steps.len()).find(|&at| {
            self.steps[at].is_turn_start()
                && self.steps.get(at + 1).is_some_and(Step::follows_turn_start)
        })
    }

    /// Whether a turn runs, or is due to start.
    fn turn_ahead(&self) -> bool {
        self.turn_running || self.turn_due().is_some()
    }

    /// Puts a new turn that reads the unread prompts: at once, so before anything waited for
    /// and before a turn the agent starts by itself.
    fn put_turn_for_unread(&mut self) {
        let turn = self.turn_for_unread(Duration::ZERO);
        let at = self
            .steps
            .iter()
            .position(|step| step.is_wait() || step.is_turn_start())
            .unwrap_or(self.steps.len());
        let rest = self.steps.split_off(at);
        self.steps.extend(turn);
        self.steps.extend(rest);
    }

    fn has_read_all(&self) -> bool {
        self.steps
            .iter()
            .any(|step| matches!(step, Step::ReadAll { .. }))
    }

    /// Where in `steps` the turn that runs, or is due to start, can first read a prompt: after
    /// its `turn_started`, the deferred prompts, and the start of a Hub command's compaction
    /// (which must directly follow `turn_started`).
    fn read_index(&self) -> usize {
        let start = if self.turn_running {
            0
        } else {
            self.turn_due().map_or(0, |at| at + 1)
        };
        start
            + self
                .steps
                .iter()
                .skip(start)
                .take_while(|step| step.follows_turn_start())
                .count()
    }

    fn takes(&self) -> usize {
        self.steps
            .iter()
            .filter(|step| matches!(step, Step::Take))
            .count()
    }

    fn unread_at_a_step(&self) -> usize {
        self.unread
            .iter()
            .filter(|unread| !unread.leaving && unread.read == ReadAt::Step)
            .count()
    }

    /// Puts a `Take` for each unread `ReadAt::Step` prompt that has none, unless the agent
    /// cannot read now. `after_wait`: not before the wait running now is over.
    fn place_takes(&mut self, after_wait: bool) {
        if self.stopping || self.has_read_all() {
            return;
        }
        let missing = self.unread_at_a_step().saturating_sub(self.takes());
        let last = self
            .steps
            .iter()
            .rposition(|step| matches!(step, Step::Take));
        let at = match last {
            Some(last) => last + 1,
            None if self.turn_running && self.blocked() => return,
            None => {
                let at = self.read_index();
                let waiting = at == 0 && self.steps.front().is_some_and(Step::is_wait);
                at + usize::from(after_wait && waiting)
            }
        };
        for _ in 0..missing {
            self.steps.insert(at, Step::Take);
        }
    }

    /// The prompt is no longer unread, nor deferred.
    fn forget(&mut self, prompt_id: &str) {
        self.unread.retain(|unread| unread.prompt_id != prompt_id);
        self.deferred.retain(|deferred| deferred != prompt_id);
        while self.takes() > self.unread_at_a_step() {
            let last = self
                .steps
                .iter()
                .rposition(|step| matches!(step, Step::Take));
            if let Some(last) = last {
                self.steps.remove(last);
            }
        }
    }

    /// The steps of a new turn that reads the unread prompts, after `delay`. The rule of the
    /// first one plays the turn.
    fn turn_for_unread(&mut self, delay: Duration) -> Vec<Step> {
        let mut steps = Vec::new();
        if !delay.is_zero() {
            steps.push(Step::Delay(delay));
        }
        steps.push(Step::Event(SessionEvent::TurnStarted {}));
        steps.push(Step::ReadDeferred);
        steps.push(Step::ReadAll {
            now: false,
            opens: true,
        });
        let first = self
            .unread
            .iter_mut()
            .find(|unread| !unread.leaving && unread.read != ReadAt::Never);
        let body = first.map_or_else(Vec::new, |first| std::mem::take(&mut first.steps));
        if body.is_empty() {
            steps.push(Step::Event(SessionEvent::TurnEnded(TurnEnd::Done)));
        }
        steps.extend(body);
        steps
    }

    /// The steps that close every open request for `send_now`: cancelled, or as the answer or
    /// interrupt that is closing it already does, whose own `request_closed` they replace.
    fn close_requests(&mut self) -> Vec<Step> {
        let mut closed = Vec::new();
        for request in &self.open_requests {
            let request_id = &request.request_id;
            let mut outcome = RequestOutcome::Cancelled;
            let mut label = None;
            if self.closing.contains(request_id) {
                let put = self.steps.iter().rposition(|step| {
                    matches!(step, Step::Event(SessionEvent::RequestClosed { request_id: id, .. }) if id == request_id)
                });
                if let Some(Step::Event(SessionEvent::RequestClosed {
                    outcome: put_outcome,
                    label: put_label,
                    ..
                })) = put.and_then(|at| self.steps.remove(at))
                {
                    outcome = put_outcome;
                    label = put_label;
                }
            }
            closed.push(Step::CloseRequest {
                request_id: request_id.clone(),
                outcome,
                label,
            });
        }
        self.closing.clear();
        closed
    }

    /// The open request `request_id`, unless a `send_now` is closing it already.
    fn waiting_request(&self, request_id: &str) -> Result<&Request, DriverError> {
        let closing = self.steps.iter().any(
            |step| matches!(step, Step::CloseRequest { request_id: id, .. } if id == request_id),
        );
        self.open_requests
            .iter()
            .find(|open| open.request_id == request_id && !closing)
            .ok_or_else(|| DriverError::Protocol(format!("no request {request_id}")))
    }

    fn close_answered(&mut self, request_id: &str, label: String) {
        self.closing.push(request_id.to_string());
        self.steps
            .push_back(Step::Event(SessionEvent::RequestClosed {
                request_id: request_id.to_string(),
                outcome: RequestOutcome::Answered,
                label: Some(label),
                by: None,
            }));
    }

    fn put_front(&mut self, steps: Vec<Step>) {
        for step in steps.into_iter().rev() {
            self.steps.push_front(step);
        }
    }

    /// Hands out what a `Take` at the front stands for; `None` when there is nothing to read
    /// now (`place_takes` puts it again when there is).
    fn take_one(&mut self) -> Option<SessionEvent> {
        if self.blocked() || !self.turn_running {
            return None;
        }
        let at = self
            .unread
            .iter()
            .position(|unread| !unread.leaving && unread.read == ReadAt::Step)?;
        let unread = self.unread.remove(at);
        let steps = if unread.joined {
            without_turn_end(unread.steps)
        } else {
            unread.steps
        };
        self.put_front(steps);
        Some(SessionEvent::PromptTaken {
            prompt_id: unread.prompt_id,
            mid_turn: true,
        })
    }

    /// Hands out the next `prompt_taken` of a `ReadAll`, which goes back to the front for the
    /// one after it; `None` when it is done.
    fn read_next(&mut self, now: bool, opens: bool) -> Option<SessionEvent> {
        if !now && !opens && self.blocked() {
            // A step of the prompt before asks something: the rest are read once it is closed.
            for unread in &mut self.unread {
                if unread.read != ReadAt::Never {
                    unread.read = ReadAt::Step;
                    unread.joined = true;
                }
            }
            return None;
        }
        let at = self
            .unread
            .iter()
            .position(|unread| !unread.leaving && (now || unread.read != ReadAt::Never))?;
        let unread = self.unread.remove(at);
        self.steps.push_front(Step::ReadAll { now, opens: false });
        if !now {
            self.put_front(without_turn_end(unread.steps));
        }
        Some(SessionEvent::PromptTaken {
            prompt_id: unread.prompt_id,
            mid_turn: !opens,
        })
    }

    /// Ends the session at once with `exited`, dropping every reply still due.
    fn end_with(&mut self, reason: Option<String>) {
        self.steps.clear();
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
            SessionEvent::Ready { efforts, .. } | SessionEvent::EffortChanged { efforts, .. } => {
                self.efforts = efforts.clone();
            }
            SessionEvent::Request(request) => {
                self.open_requests
                    .retain(|open| open.request_id != request.request_id);
                self.closing.retain(|id| *id != request.request_id);
                self.open_requests.push(request.clone());
            }
            SessionEvent::RequestClosed { request_id, .. } => {
                self.open_requests
                    .retain(|open| open.request_id != *request_id);
                self.closing.retain(|id| id != request_id);
                if self.turn_running {
                    self.place_takes(false);
                }
            }
            SessionEvent::CompactStarted { .. } => self.compacting = true,
            SessionEvent::CompactEnded { .. } => {
                self.compacting = false;
                if self.turn_running {
                    self.place_takes(false);
                }
            }
            SessionEvent::PromptTaken { prompt_id, .. }
            | SessionEvent::PromptDropped { prompt_id, .. } => self.forget(prompt_id),
            SessionEvent::PromptDeferred { prompt_id } => {
                self.forget(prompt_id);
                self.deferred.push(prompt_id.clone());
            }
            SessionEvent::TurnStarted {} => self.turn_running = true,
            SessionEvent::TurnEnded(_) => {
                self.turn_running = false;
                self.compacting = false;
                self.stopping = false;
                self.steps.retain(|step| !matches!(step, Step::Take));
                let delay = self
                    .unread
                    .iter()
                    .find(|unread| !unread.leaving && unread.read != ReadAt::Never)
                    .map(|unread| unread.turn_delay);
                if let Some(delay) = delay
                    && !self.has_read_all()
                {
                    let turn = self.turn_for_unread(delay);
                    self.put_front(turn);
                }
            }
            SessionEvent::Exited { .. } => {
                self.ended = true;
                self.steps.clear();
                self.unread.clear();
                self.deferred.clear();
                self.hung.clear();
                self.hung_lists.clear();
                self.open_requests.clear();
                self.closing.clear();
                self.turn_running = false;
            }
            _ => {}
        }
        event
    }
}

fn without_turn_end(mut steps: Vec<Step>) -> Vec<Step> {
    steps.retain(|step| !matches!(step, Step::Event(SessionEvent::TurnEnded(_))));
    steps
}

/// The label of an answer: the option's label; for questions, the labels picked for each
/// question (in the request's order), then the person's own words, joined with `", "`, the
/// questions joined with `"; "`.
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
        Answer::Answers { answers, own } => request
            .questions
            .iter()
            .map(|question| {
                answers
                    .get(&question.id)
                    .into_iter()
                    .flatten()
                    .map(|id| label_of(&question.options, id))
                    .chain(own.get(&question.id).cloned())
                    .collect::<Vec<_>>()
                    .join(", ")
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
                    let until = Instant::now() + *delay;
                    self.steps[0] = Step::Until(until);
                }
                Some(Step::Until(until)) => {
                    tokio::time::sleep_until(*until).await;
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
                    Some(Step::Take) => {
                        if let Some(event) = self.take_one() {
                            return Some(event);
                        }
                    }
                    Some(Step::ReadAll { now, opens }) => {
                        if let Some(event) = self.read_next(now, opens) {
                            return Some(event);
                        }
                    }
                    Some(Step::ReadDeferred) => {
                        if !self.deferred.is_empty() {
                            let prompt_id = self.deferred.remove(0);
                            self.steps.push_front(Step::ReadDeferred);
                            return Some(SessionEvent::PromptTaken {
                                prompt_id,
                                mid_turn: false,
                            });
                        }
                    }
                    Some(Step::CloseRequest {
                        request_id,
                        outcome,
                        label,
                    }) => {
                        // Not through `hand_out`: whether the unread prompts are read now is up
                        // to `send_now`, not to the request being closed.
                        let open = self
                            .open_requests
                            .iter()
                            .position(|open| open.request_id == request_id);
                        if let Some(open) = open {
                            self.open_requests.remove(open);
                            self.closing.retain(|id| *id != request_id);
                            return Some(SessionEvent::RequestClosed {
                                request_id,
                                outcome,
                                label,
                                by: None,
                            });
                        }
                    }
                    Some(Step::Delay(_) | Step::Until(_)) | None => {}
                },
            }
        }
    }

    async fn prompt(&mut self, prompt: &Prompt) -> Result<(), DriverError> {
        if self.ended {
            return Err(DriverError::Exited);
        }
        let script = self.command(ScriptCall::Prompt {
            agent_session_id: self.id(),
            text: prompt.text.clone(),
            pictures: ScriptPicture::all_of(prompt),
        })?;
        let rule = first_refusing_match(script.prompts, &prompt.text);
        if let Some(error) = rule.as_ref().and_then(|rule| rule.error.as_ref()) {
            return Err(error.to_driver_error());
        }
        self.steps
            .push_back(Step::Event(SessionEvent::TurnStarted {}));
        self.steps.push_back(Step::ReadDeferred);
        match rule {
            Some(rule) => self.push_steps(rule.steps),
            None => self
                .steps
                .push_back(Step::Event(SessionEvent::TurnEnded(TurnEnd::Done))),
        }
        Ok(())
    }

    async fn add_prompt(&mut self, prompt_id: &str, prompt: &Prompt) -> Result<(), DriverError> {
        if self.ended {
            return Err(DriverError::Exited);
        }
        let script = self.command(ScriptCall::AddPrompt {
            agent_session_id: self.id(),
            prompt_id: prompt_id.to_string(),
            text: prompt.text.clone(),
            pictures: ScriptPicture::all_of(prompt),
        })?;
        let rule = add_prompt_rule(script.add_prompts, &prompt.text);
        if let Some(error) = &rule.error {
            return Err(error.to_driver_error());
        }
        self.unread.push(Unread {
            prompt_id: prompt_id.to_string(),
            read: rule.read,
            turn_delay: match rule.read {
                ReadAt::Turn => Duration::from_millis(rule.turn_delay_ms),
                ReadAt::Step | ReadAt::Never => Duration::ZERO,
            },
            steps: rule.steps.into_iter().map(Step::from).collect(),
            joined: false,
            leaving: false,
        });
        if rule.read == ReadAt::Never || self.ending() {
            return Ok(());
        }
        if !self.turn_ahead() {
            self.put_turn_for_unread();
        } else if rule.read == ReadAt::Step {
            self.place_takes(true);
        }
        Ok(())
    }

    async fn send_now(&mut self, force: bool) -> Result<Reply, DriverError> {
        if self.ended {
            return Err(DriverError::Exited);
        }
        let script = self.command(ScriptCall::SendNow {
            agent_session_id: self.id(),
            force,
        })?;
        let script = if force {
            script.force_send_now
        } else {
            script.send_now
        };
        let (sender, receiver) = oneshot::channel();
        if self.unread.iter().all(|unread| unread.leaving) {
            let _ = sender.send(Ok(()));
            return Ok(receiver);
        }
        if self.ending() {
            // Dropped with the session.
            self.hung.push(sender);
            return Ok(receiver);
        }
        if script.reply != ReplyKind::Ok {
            self.queue_reply(script.reply, &script.message, script.delay_ms, sender, None);
            return Ok(receiver);
        }
        let reply = Step::Reply {
            sender,
            result: Ok(()),
            event: None,
        };
        let mut front = self.close_requests();
        if script.delay_ms > 0 {
            front.push(Step::Delay(Duration::from_millis(script.delay_ms)));
        }
        if !script.read {
            front.push(reply);
            self.put_front(front);
            return Ok(receiver);
        }

        self.steps.retain(|step| !matches!(step, Step::Take));
        if !self.turn_ahead() {
            // Only prompts the script never has read are left after the turn.
            self.put_turn_for_unread();
        } else if self.steps.front().is_some_and(Step::is_wait) {
            self.steps.pop_front();
        }
        let at = self.read_index();
        let opens = matches!(self.steps.get(at), Some(Step::ReadAll { opens: true, .. }));
        let mut rest = self.steps.split_off(at);
        if force {
            let leaving = |step: &Step| match step {
                Step::Event(
                    SessionEvent::PromptDropped { prompt_id, .. }
                    | SessionEvent::PromptDeferred { prompt_id },
                ) => self
                    .unread
                    .iter()
                    .any(|unread| unread.leaving && unread.prompt_id == *prompt_id),
                _ => false,
            };
            rest.retain(|step| step.is_answer() || leaving(step));
            // The replies still due come at once, before the delay of this one.
            for step in std::mem::take(&mut rest).into_iter().rev() {
                front.insert(0, step);
            }
            let steps = script.steps.map_or_else(
                || vec![Step::Event(SessionEvent::TurnEnded(TurnEnd::Done))],
                |steps| steps.into_iter().map(Step::from).collect(),
            );
            rest.extend(steps);
            self.stopping = false;
        }
        self.steps.push_back(Step::ReadAll { now: true, opens });
        self.steps.push_back(reply);
        self.steps.append(&mut rest);
        self.put_front(front);
        Ok(receiver)
    }

    fn can_send_now(&self) -> bool {
        self.can_send_now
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
        let rule = first_refusing_match(script.commands, &text_of(cmd));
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
            // An `exited` that `close` or `kill` put stays too, so the session still ends.
            self.steps.retain(|step| {
                step.is_answer() || matches!(step, Step::Event(SessionEvent::Exited { .. }))
            });
        }
        self.queue_reply(script.reply, &script.message, script.delay_ms, sender, None);
        if script.reply == ReplyKind::Ok {
            self.closing.clear();
            for request in &self.open_requests {
                self.closing.push(request.request_id.clone());
                self.steps
                    .push_back(Step::Event(SessionEvent::RequestClosed {
                        request_id: request.request_id.clone(),
                        outcome: RequestOutcome::Cancelled,
                        label: None,
                        by: None,
                    }));
            }
            for unread in &mut self.unread {
                unread.leaving = true;
                let prompt_id = unread.prompt_id.clone();
                self.steps.push_back(Step::Event(match script.unread {
                    OnInterrupt::Drop => SessionEvent::PromptDropped {
                        prompt_id,
                        reason: None,
                    },
                    OnInterrupt::Defer => SessionEvent::PromptDeferred { prompt_id },
                }));
            }
            self.push_steps(script.steps);
            self.stopping = script.end_turn && self.turn_running;
            if self.stopping {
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
        let label = answer_label(self.waiting_request(request_id)?, &answer);
        self.close_answered(request_id, label);
        let text = serde_json::to_string(&answer).unwrap_or_default();
        if let Some(steps) = first_match(script.answers, &text) {
            self.push_steps(steps);
        }
        Ok(())
    }

    async fn refuse(&mut self, request_id: &str, words: &str) -> Result<(), DriverError> {
        if self.ended {
            return Err(DriverError::Exited);
        }
        self.command(ScriptCall::Refuse {
            agent_session_id: self.id(),
            request_id: request_id.to_string(),
            words: words.to_string(),
        })?;
        self.waiting_request(request_id)?;
        self.close_answered(request_id, REPLIED.to_string());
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

    async fn set_effort(&mut self, effort: &str) -> Result<Reply, DriverError> {
        let call = ScriptCall::SetEffort {
            agent_session_id: self.id(),
            effort: effort.to_string(),
        };
        let event = SessionEvent::EffortChanged {
            efforts: self.efforts.clone(),
            effort: Some(effort.to_string()),
        };
        self.switch(call, |script| script.set_effort, event).await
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
