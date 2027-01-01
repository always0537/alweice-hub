use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use tokio::io::{AsyncRead, AsyncReadExt};

pub(super) const KEPT: usize = 64 * 1024;

const LONGEST_REST_OF_A_CHAR: usize = 3;

#[derive(Default)]
pub(super) struct End {
    kept: VecDeque<u8>,
    is_cut: bool,
}

fn continues_a_char(byte: u8) -> bool {
    byte & 0b1100_0000 == 0b1000_0000
}

impl End {
    pub(super) fn add(&mut self, bytes: &[u8]) {
        self.kept.extend(bytes);
        let too_many = self.kept.len().saturating_sub(KEPT);
        self.is_cut |= too_many > 0;
        self.kept.drain(..too_many);
    }

    pub(super) async fn read_from(end: &Mutex<End>, pipe: Option<impl AsyncRead + Unpin>) {
        let Some(mut pipe) = pipe else { return };
        let mut chunk = [0u8; 8192];
        while let Ok(read) = pipe.read(&mut chunk).await
            && read > 0
        {
            let mut end = end.lock().unwrap_or_else(PoisonError::into_inner);
            end.add(&chunk[..read]);
        }
    }

    pub(super) fn into_text(mut self) -> String {
        let kept = self.kept.make_contiguous();
        let rest = kept.iter().take(LONGEST_REST_OF_A_CHAR);
        let rest = match self.is_cut {
            true => rest.take_while(|byte| continues_a_char(**byte)).count(),
            false => 0,
        };
        String::from_utf8_lossy(&kept[rest..]).into_owned()
    }
}
