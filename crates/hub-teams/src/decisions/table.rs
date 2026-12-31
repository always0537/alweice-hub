use crate::act::{MailEnd, MailState};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Letter {
    Asks,
    Reminder,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Handed {
    #[default]
    NotYet,
    NotTaken,
    At(MailState),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Do {
    Hand(Letter),
    AskUser,
    Wait,
}

pub(super) fn what_to_do(asks: Handed, reminder: Handed, lead_has_ended: bool) -> Do {
    if lead_has_ended {
        return Do::AskUser;
    }
    let done = Handed::At(MailState::Over { end: MailEnd::Done });
    match (asks, reminder) {
        (Handed::NotYet, _) => Do::Hand(Letter::Asks),
        (asks, Handed::NotYet) if asks == done => Do::Hand(Letter::Reminder),
        (asks, reminder) => {
            let last = if asks == done { reminder } else { asks };
            match last {
                Handed::At(MailState::Waiting | MailState::Read) => Do::Wait,
                _ => Do::AskUser,
            }
        }
    }
}
