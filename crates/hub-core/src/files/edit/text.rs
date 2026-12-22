//! A text file's bytes as text, and changes to that text put back into the bytes (PRD-40,
//! ADR-40-3). Pure functions: no disk, no HTTP.
//!
//! The text has no byte order mark and every line end (`\r\n`, `\n`, a lone `\r`) is one `\n`.
//! Positions are UTF-16 code units of that text, as in JavaScript.

#[cfg(test)]
mod tests;

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE};

use crate::files::content::{ENCODING_SAMPLE, sniff};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Eol {
    Lf,
    Crlf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Decoded {
    pub text: String,
    /// The WHATWG name in lower case.
    pub encoding: String,
    /// The file starts with the byte order mark of `encoding`.
    pub bom: bool,
    /// The more common line end; a lone `\r` counts for neither.
    pub eol: Eol,
    /// Every byte could be read in `encoding`.
    pub readable: bool,
}

/// `encoding`: guessed as `GET /api/files/content` does when not given or not known.
pub(crate) fn decode(bytes: &[u8], encoding: Option<&str>) -> Decoded {
    let encoding = encoding
        .and_then(|name| Encoding::for_label(name.as_bytes()))
        .unwrap_or_else(|| guess(bytes));
    let mark = mark_length(bytes, encoding);
    let (raw, broken) = encoding.decode_without_bom_handling(&bytes[mark..]);
    let crlf = raw.matches("\r\n").count();
    let lf = raw.matches('\n').count() - crlf;
    Decoded {
        text: one_line_end(&raw),
        encoding: encoding.name().to_ascii_lowercase(),
        bom: mark > 0,
        eol: if crlf > lf { Eol::Crlf } else { Eol::Lf },
        readable: !broken,
    }
}

fn guess(bytes: &[u8]) -> &'static Encoding {
    let sample = &bytes[..bytes.len().min(ENCODING_SAMPLE)];
    sniff(sample, sample.len() == bytes.len())
        .1
        .and_then(|name| Encoding::for_label(name.as_bytes()))
        .unwrap_or(UTF_8)
}

/// The byte order mark a file in `encoding` may start with; empty when it has none.
fn mark_of(encoding: &'static Encoding) -> &'static [u8] {
    if encoding == UTF_8 {
        b"\xEF\xBB\xBF"
    } else if encoding == UTF_16LE {
        b"\xFF\xFE"
    } else if encoding == UTF_16BE {
        b"\xFE\xFF"
    } else {
        b""
    }
}

fn mark_length(bytes: &[u8], encoding: &'static Encoding) -> usize {
    let mark = mark_of(encoding);
    if bytes.starts_with(mark) {
        mark.len()
    } else {
        0
    }
}

fn one_line_end(text: &str) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.to_string()
    }
}
