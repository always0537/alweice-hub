use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, Weak};

use axum::body::Bytes;
use tokio::sync::Notify;

use crate::db::EndReason;
use crate::input::Input;
use crate::screen::Rgb;
use crate::terminals::lock;

#[derive(Clone, Copy)]
pub(crate) struct Colors {
    pub(crate) fg: Rgb,
    pub(crate) bg: Rgb,
}

pub(crate) enum ToSend {
    Screen,
    Output(Bytes),
    Ended(EndReason),
}

#[derive(Clone, Copy, PartialEq)]
enum Next {
    FirstSize,
    Screen,
    Output,
}

struct State {
    next: Next,
    output: VecDeque<Bytes>,
    end: Option<EndReason>,
    is_alone: bool,
    has_the_size: bool,
    colors: Option<Colors>,
}

pub(crate) struct Viewer {
    is_owner: bool,
    input: Weak<Input>,
    state: Mutex<State>,
    changed: Notify,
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
            state: Mutex::new(State {
                next,
                output: VecDeque::new(),
                end: joining.end,
                is_alone: joining.is_alone,
                has_the_size: false,
                colors: None,
            }),
            changed: Notify::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    pub(crate) fn is_owner(&self) -> bool {
        self.is_owner
    }

    pub(crate) fn write(&self, data: String) -> bool {
        let input = self.input.upgrade();
        input.map(|input| input.typed(data.into_bytes())).is_some()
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
        state.output.clear();
        if state.next == Next::Output {
            state.next = Next::Screen;
        }
        self.changed.notify_one();
    }

    pub(crate) fn show(&self, output: Bytes) {
        let mut state = self.state();
        if state.next == Next::Output {
            state.output.push_back(output);
            self.changed.notify_one();
        }
    }

    pub(crate) fn takes_screen(&self) {
        self.state().next = Next::Output;
    }

    pub(crate) fn ended(&self, reason: EndReason) {
        self.state().end = Some(reason);
        self.stop_waiting_for_a_size();
        self.changed.notify_one();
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

impl State {
    fn take(&mut self) -> Option<ToSend> {
        match self.next {
            Next::FirstSize => None,
            Next::Screen => Some(ToSend::Screen),
            Next::Output => {
                let output = self.output.pop_front().map(ToSend::Output);
                output.or_else(|| self.end.take().map(ToSend::Ended))
            }
        }
    }
}
