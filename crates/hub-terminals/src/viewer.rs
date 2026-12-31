use std::collections::VecDeque;
use std::future::pending;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use axum::body::Bytes;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, watch};

use crate::db::EndReason;
use crate::input::Input;
use crate::screen::Rgb;
use crate::terminals::lock;

const MAX_UNACKED: usize = 128 * 1024;
const MAX_HELD: usize = 512 * 1024;
const CAUGHT_UP_BELOW: usize = 64 * 1024;
const MAX_PIECE: usize = 64 * 1024;

const MAX_INPUT_WAITING: usize = 1024 * 1024;

#[derive(Clone, Copy)]
pub(crate) struct Colors {
    pub(crate) fg: Rgb,
    pub(crate) bg: Rgb,
}

pub(crate) enum ToSend {
    Screen,
    ScreenEnd,
    Output(Bytes),
    Ended(EndReason),
}

#[derive(Clone, Copy, PartialEq)]
enum Next {
    FirstSize,
    CatchUp,
    Screen,
    Output,
}

struct State {
    next: Next,
    drawing: Option<VecDeque<Bytes>>,
    output: VecDeque<Bytes>,
    held: usize,
    unacked: usize,
    end: Option<EndReason>,
    is_alone: bool,
    has_the_size: bool,
    colors: Option<Colors>,
}

pub(crate) struct Viewer {
    is_owner: bool,
    input: Weak<Input>,
    room: Arc<Semaphore>,
    state: Mutex<State>,
    changed: Notify,
    sent_away: watch::Sender<Option<u16>>,
}

pub(crate) struct Joining {
    pub(crate) is_owner: bool,
    pub(crate) is_alone: bool,
    pub(crate) has_screen: bool,
    pub(crate) input: Weak<Input>,
    pub(crate) end: Option<EndReason>,
}

impl Viewer {
    pub(crate) fn new(joining: Joining) -> Viewer {
        let next = match joining {
            Joining {
                has_screen: false, ..
            } => Next::Output,
            Joining { is_owner: true, .. } => Next::FirstSize,
            _ => Next::Screen,
        };
        Viewer {
            is_owner: joining.is_owner,
            input: joining.input,
            room: Arc::new(Semaphore::new(MAX_INPUT_WAITING)),
            state: Mutex::new(State {
                next,
                drawing: None,
                output: VecDeque::new(),
                held: 0,
                unacked: 0,
                end: joining.end,
                is_alone: joining.is_alone,
                has_the_size: false,
                colors: None,
            }),
            changed: Notify::new(),
            sent_away: watch::Sender::new(None),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    pub(crate) fn is_owner(&self) -> bool {
        self.is_owner
    }

    pub(crate) async fn room_for(&self, data: &str) -> Option<OwnedSemaphorePermit> {
        let needed = data.len() as u32;
        self.room.clone().acquire_many_owned(needed).await.ok()
    }

    pub(crate) fn write(&self, data: String, room: OwnedSemaphorePermit) -> bool {
        let input = self.input.upgrade();
        input
            .map(|input| input.write(data.into_bytes(), room))
            .is_some()
    }

    pub(crate) fn acked(&self, bytes: usize) {
        let mut state = self.state();
        state.unacked = state.unacked.saturating_sub(bytes);
        self.changed.notify_one();
    }

    pub(crate) fn takes_the_size_by_opening(&self) -> bool {
        std::mem::take(&mut self.state().is_alone)
    }

    pub(crate) fn has_the_size(&self) -> bool {
        self.state().has_the_size
    }

    pub(crate) fn set_has_the_size(&self, has_it: bool) {
        self.state().has_the_size = has_it;
    }

    pub(crate) fn colors(&self) -> Option<Colors> {
        self.state().colors
    }

    pub(crate) fn set_colors(&self, colors: Colors) {
        self.state().colors = Some(colors);
    }

    pub(crate) fn stop_waiting_for_a_size(&self) {
        let mut state = self.state();
        if state.next == Next::FirstSize {
            state.next = Next::Screen;
            self.changed.notify_one();
        }
    }

    pub(crate) fn needs_screen(&self) {
        let mut state = self.state();
        state.drop_held();
        if state.next == Next::Output {
            state.next = Next::Screen;
        }
        self.changed.notify_one();
    }

    pub(crate) fn show(&self, output: Bytes) {
        let mut state = self.state();
        if state.next != Next::Output {
            return;
        }
        if state.held + output.len() > MAX_HELD {
            state.drop_held();
            state.next = Next::CatchUp;
        } else {
            state.held += output.len();
            state.output.push_back(output);
        }
        self.changed.notify_one();
    }

    pub(crate) fn takes_screen(&self, drawing: Vec<u8>) {
        let mut rest = Bytes::from(drawing);
        let mut pieces = VecDeque::new();
        while rest.len() > MAX_PIECE {
            pieces.push_back(rest.split_to(MAX_PIECE));
        }
        pieces.push_back(rest);
        let mut state = self.state();
        state.next = Next::Output;
        state.drawing = Some(pieces);
    }

    pub(crate) fn ended(&self, reason: EndReason) {
        self.state().end = Some(reason);
        self.stop_waiting_for_a_size();
        self.changed.notify_one();
    }

    pub(crate) fn send_away(&self, code: u16) {
        self.sent_away.send_replace(Some(code));
    }

    pub(crate) async fn sent_away(&self) -> u16 {
        let mut code = self.sent_away.subscribe();
        loop {
            if let Some(code) = *code.borrow_and_update() {
                return code;
            }
            if code.changed().await.is_err() {
                return pending().await;
            }
        }
    }

    pub(crate) async fn next(&self) -> ToSend {
        loop {
            if let Some(next) = self.state().take() {
                return next;
            }
            self.changed.notified().await;
        }
    }
}

fn take_if_it_fits(waiting: &mut VecDeque<Bytes>, unacked: &mut usize) -> Option<Bytes> {
    let first = waiting.pop_front_if(|first| *unacked + first.len() <= MAX_UNACKED)?;
    *unacked += first.len();
    Some(first)
}

impl State {
    fn take(&mut self) -> Option<ToSend> {
        if let Some(pieces) = &mut self.drawing {
            let Some(piece) = take_if_it_fits(pieces, &mut self.unacked) else {
                let is_all_sent = pieces.is_empty();
                return is_all_sent.then(|| {
                    self.drawing = None;
                    ToSend::ScreenEnd
                });
            };
            return Some(ToSend::Output(piece));
        }
        match self.next {
            Next::FirstSize => None,
            Next::CatchUp if self.unacked >= CAUGHT_UP_BELOW => None,
            Next::CatchUp | Next::Screen => Some(ToSend::Screen),
            Next::Output => {
                if self.output.is_empty() {
                    return self.end.take().map(ToSend::Ended);
                }
                let output = take_if_it_fits(&mut self.output, &mut self.unacked)?;
                self.held -= output.len();
                Some(ToSend::Output(output))
            }
        }
    }

    fn drop_held(&mut self) {
        self.output.clear();
        self.held = 0;
    }
}
