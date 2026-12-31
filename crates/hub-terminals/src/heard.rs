use std::ops::RangeInclusive;

use serde::Deserialize;

use crate::beats::Beats;
use crate::display::Size;
use crate::screen::Rgb;
use crate::viewer::{Colors, Viewer};

#[cfg(test)]
mod tests;

const MAX_INPUT: usize = 16 * 1024;

const COLS: RangeInclusive<u64> = 2..=500;
const ROWS: RangeInclusive<u64> = 1..=300;

const FOCUS_SIGNALS: [&str; 2] = ["\x1b[I", "\x1b[O"];

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum Said {
    Input {
        data: String,
        beat: u64,
        typed: bool,
    },
    Size {
        cols: u64,
        rows: u64,
        #[serde(default)]
        claim: bool,
    },
    Colors {
        fg: String,
        bg: String,
    },
    Ack {
        bytes: usize,
    },
}

pub(crate) struct Input {
    data: String,
    typed: bool,
}

pub(crate) enum Heard {
    Input(Input),
    Size { size: Size, claim: bool },
    Colors(Colors),
    Ack { bytes: usize },
}

pub(crate) fn understand(text: &str, viewer: &Viewer, beats: &Beats) -> Option<Heard> {
    match serde_json::from_str(text).ok()? {
        Said::Input { data, beat, typed } => {
            let is_anothers_focus =
                !typed && FOCUS_SIGNALS.contains(&&*data) && !viewer.has_the_size();
            let is_taken = data.len() <= MAX_INPUT && beats.is_fresh(beat) && !is_anothers_focus;
            is_taken.then_some(Heard::Input(Input { data, typed }))
        }
        Said::Size { cols, rows, claim } => {
            let size = Size {
                cols: within(COLS, cols),
                rows: within(ROWS, rows),
            };
            let is_taken = viewer.is_owner() && cols > 0 && rows > 0;
            is_taken.then_some(Heard::Size { size, claim })
        }
        Said::Colors { fg, bg } => {
            let (fg, bg) = (color(&fg)?, color(&bg)?);
            Some(Heard::Colors(Colors { fg, bg }))
        }
        Said::Ack { bytes } => Some(Heard::Ack { bytes }),
    }
}

pub(crate) async fn hand_in(input: Input, viewer: &Viewer, beats: &Beats) -> bool {
    let Input { data, typed } = input;
    let Some(room) = beats.without_aging(viewer.room_for(&data)).await else {
        return false;
    };
    viewer.write(data, room) && typed
}

fn within(range: RangeInclusive<u64>, side: u64) -> u16 {
    side.clamp(*range.start(), *range.end()) as u16
}

fn color(hex: &str) -> Option<Rgb> {
    let digits = hex.strip_prefix('#').filter(|digits| digits.len() == 6)?;
    if !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some(Rgb { r, g, b })
}
