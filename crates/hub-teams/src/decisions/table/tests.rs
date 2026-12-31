use super::*;
use crate::act::KeptWhy;

const NOT_YET: Handed = Handed::NotYet;
const WAITING: Handed = Handed::At(MailState::Waiting);
const READ: Handed = Handed::At(MailState::Read);
const DROPPED: Handed = Handed::At(MailState::Dropped);
const HAND_ASKS: Do = Do::Hand(Letter::Asks);
const REMIND: Do = Do::Hand(Letter::Reminder);

const fn over(end: MailEnd) -> Handed {
    Handed::At(MailState::Over { end })
}

const fn kept(why: KeptWhy) -> Handed {
    Handed::At(MailState::Kept { why })
}

const NOT_DONE: [Handed; 8] = [
    Handed::NotTaken,
    DROPPED,
    over(MailEnd::Failed),
    over(MailEnd::Stopped),
    kept(KeptWhy::Ended),
    kept(KeptWhy::Quota),
    kept(KeptWhy::Stopped),
    kept(KeptWhy::Later),
];

#[test]
fn each_row_of_the_table() {
    let done = over(MailEnd::Done);
    let mut rows = vec![
        (NOT_YET, NOT_YET, HAND_ASKS),
        (WAITING, NOT_YET, Do::Wait),
        (READ, NOT_YET, Do::Wait),
        (done, NOT_YET, REMIND),
        (done, WAITING, Do::Wait),
        (done, READ, Do::Wait),
        (done, done, Do::AskUser),
    ];
    rows.extend(NOT_DONE.map(|asks| (asks, NOT_YET, Do::AskUser)));
    rows.extend(NOT_DONE.map(|reminder| (done, reminder, Do::AskUser)));
    for (asks, reminder, wanted) in rows {
        assert_eq!(
            what_to_do(asks, reminder, false),
            wanted,
            "{asks:?} {reminder:?}"
        );
        assert_eq!(what_to_do(asks, reminder, true), Do::AskUser);
    }
}
