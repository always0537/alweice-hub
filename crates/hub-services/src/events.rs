//! Reading the one answer waited for out of an event stream (SSE).

use std::io::{self, BufRead, BufReader, Read};

use crate::mcp::is_answer;

pub(crate) enum Found {
    Answer(Vec<u8>),
    /// One event has more than the limit.
    TooLarge,
    /// The stream ended without it.
    End,
}

/// Reads until the answer to request `id` is there, not until the service closes the stream, which
/// it may never do. No event may have more than `limit` bytes.
pub(crate) fn answer_in(stream: impl Read, id: u64, limit: usize) -> io::Result<Found> {
    let mut stream = BufReader::new(stream);
    let mut data = Vec::new();
    loop {
        let mut line = Vec::new();
        let left = (limit + 2).saturating_sub(data.len()) as u64;
        let read = (&mut stream).take(left).read_until(b'\n', &mut line)?;
        if read > 0 && line.last() != Some(&b'\n') && read as u64 == left {
            return Ok(Found::TooLarge);
        }
        while line.last().is_some_and(|c| matches!(c, b'\n' | b'\r')) {
            line.pop();
        }
        if let Some(text) = line.strip_prefix(b"data:") {
            data.extend_from_slice(text.strip_prefix(b" ").unwrap_or(text));
            data.push(b'\n');
        } else if line.is_empty() && is_answer(&data, id) {
            return Ok(Found::Answer(data));
        } else if read == 0 {
            return Ok(Found::End);
        } else if line.is_empty() {
            data.clear();
        }
    }
}

#[cfg(test)]
mod tests;
