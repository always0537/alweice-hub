//! A text file's bytes as text, and changes to that text put back into the bytes (PRD-40,
//! ADR-40-3). Pure functions: no disk, no HTTP.
//!
//! The text has no byte order mark and every line end (`\r\n`, `\n`, a lone `\r`) is one `\n`.
//! Positions are UTF-16 code units of that text, as in JavaScript.

#[cfg(test)]
mod tests;

use encoding_rs::{
    Decoder, Encoder, EncoderResult, Encoding, ISO_2022_JP, REPLACEMENT, UTF_8, UTF_16BE, UTF_16LE,
    X_USER_DEFINED,
};
use serde::{Deserialize, Serialize};

use crate::files::content::{ENCODING_SAMPLE, sniff};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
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

/// Replaces `from..to` of the text with `insert`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Change {
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ApplyError {
    /// `ch` would not read back as itself; `at` is its position in the changed text.
    Unencodable {
        ch: char,
        at: usize,
    },
    BadChanges,
    BadEncoding,
}

/// `changes`, in order and apart from each other, put into `bytes`. What they do not touch is
/// copied as it is: encoding it again could change it (Big5 has two spellings of some
/// characters). Reading the result gives the text with the changes, or this is an error.
pub(crate) fn apply(
    bytes: &[u8],
    encoding: &str,
    eol: Eol,
    changes: &[Change],
) -> Result<Vec<u8>, ApplyError> {
    let encoding = writable(encoding)?;
    if changes.is_empty() {
        return Ok(bytes.to_vec());
    }
    let mark = &bytes[..mark_length(bytes, encoding)];
    edit(bytes, changes, Output::new(encoding, encoding, eol, mark))
}

/// The whole file in UTF-8 without a byte order mark, with `changes` put in as [`apply`] does. The
/// line ends it has stay as they are. Bytes that cannot be read become U+FFFD: only for a file
/// that is [`Decoded::readable`].
pub(crate) fn convert_to_utf8(
    bytes: &[u8],
    encoding: &str,
    eol: Eol,
    changes: &[Change],
) -> Result<Vec<u8>, ApplyError> {
    let encoding = writable(encoding)?;
    edit(bytes, changes, Output::new(encoding, UTF_8, eol, b""))
}

/// A new file with `text`. `bom` counts only for an encoding that has a byte order mark.
pub(crate) fn create(
    text: &str,
    encoding: &str,
    bom: bool,
    eol: Eol,
) -> Result<Vec<u8>, ApplyError> {
    let encoding = writable(encoding)?;
    let mark = if bom { mark_of(encoding) } else { b"" };
    let mut out = Output::new(encoding, encoding, eol, mark);
    out.write(&one_line_end(text))?;
    out.finish()
}

fn edit(bytes: &[u8], changes: &[Change], mut out: Output) -> Result<Vec<u8>, ApplyError> {
    let (source, target) = (out.source, out.encoding);
    let mark = mark_length(bytes, source);
    let (spots, broken) = locate(bytes, mark, source, changes)?;
    let mut kept_from = &Spot::between(mark);
    let mut old_position = 0;
    for (change, [from, to]) in changes.iter().zip(spots.as_chunks().0) {
        let next_position = out.position + (change.from - old_position);
        out.keep(bytes, kept_from, from, next_position)?;
        out.write(&one_line_end(&change.insert))?;
        kept_from = to;
        old_position = change.to;
    }
    out.write(&kept_from.tail)?;
    out.copy(&bytes[kept_from.end..]);
    let out = out.finish()?;
    if broken {
        // Bytes that cannot be read may join what is put next to them.
        let text = changed(bytes, source, changes).ok_or(ApplyError::BadChanges)?;
        reads_as(&out, target, &text)?;
    }
    Ok(out)
}

/// The encoding named `name`, if a character can be put anywhere in a file without looking at
/// what is before it.
fn writable(name: &str) -> Result<&'static Encoding, ApplyError> {
    Encoding::for_label(name.as_bytes())
        .filter(|e| ![ISO_2022_JP, REPLACEMENT, X_USER_DEFINED].contains(e))
        .ok_or(ApplyError::BadEncoding)
}

fn utf16_length(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// Where a position of the text is in the bytes: between two sequences, or inside one that reads
/// as more than one character.
#[derive(Debug, Clone)]
struct Spot {
    /// The sequence around the position; empty when it is between two.
    start: usize,
    end: usize,
    /// What that sequence reads as, before and after the position.
    head: String,
    tail: String,
}

impl Spot {
    fn between(at: usize) -> Spot {
        Spot {
            start: at,
            end: at,
            head: String::new(),
            tail: String::new(),
        }
    }
}

/// The spots of each change's `from` and `to`, in one pass; and whether something up to the last
/// one could not be read.
fn locate(
    bytes: &[u8],
    mark: usize,
    encoding: &'static Encoding,
    changes: &[Change],
) -> Result<(Vec<Spot>, bool), ApplyError> {
    let positions = || changes.iter().flat_map(|c| [c.from, c.to]);
    if !positions().is_sorted() {
        return Err(ApplyError::BadChanges);
    }
    let mut positions = positions().peekable();
    let mut spots = Vec::with_capacity(changes.len() * 2);
    let mut sequences = Sequences::new(bytes, mark, encoding);
    let mut position = 0;
    let mut text = String::new();
    loop {
        while positions.next_if_eq(&position).is_some() {
            spots.push(Spot::between(sequences.at));
        }
        if positions.peek().is_none() {
            return Ok((spots, sequences.broken));
        }
        if let Some(length) =
            sequences.skip_block(|length| positions.peek().is_some_and(|p| *p >= position + length))
        {
            position += length;
            continue;
        }
        let start = sequences.at;
        text.clear();
        if !sequences.read(&mut text) {
            return Err(ApplyError::BadChanges);
        }
        if text.ends_with('\r') {
            if bytes[sequences.at..].starts_with(sequences.lf) {
                sequences.read(&mut text);
            }
            text = one_line_end(&text);
        }
        let next = position + utf16_length(&text);
        while let Some(inside) = positions.next_if(|p| *p < next) {
            let split = byte_index(&text, inside - position).ok_or(ApplyError::BadChanges)?;
            spots.push(Spot {
                start,
                end: sequences.at,
                head: text[..split].to_string(),
                tail: text[split..].to_string(),
            });
        }
        position = next;
    }
}

/// `None` inside a surrogate pair.
fn byte_index(text: &str, position: usize) -> Option<usize> {
    let mut at = 0;
    for (index, ch) in text.char_indices() {
        if at >= position {
            return (at == position).then_some(index);
        }
        at += ch.len_utf16();
    }
    (at == position).then_some(text.len())
}

/// Reads bytes one sequence at a time: the fewest bytes that read as something.
struct Sequences<'a> {
    bytes: &'a [u8],
    at: usize,
    decoder: Decoder,
    ascii: bool,
    ended: bool,
    broken: bool,
    lf: &'static [u8],
    /// No block is looked at before here: the end of the last one, so none is read twice.
    block_end: usize,
}

/// More than any sequence reads as, so a decoder never stops for lack of room.
const ROOM: usize = 64;
/// How much [`Sequences::skip_block`] reads at once.
const BLOCK: usize = 64 * 1024;

impl<'a> Sequences<'a> {
    fn new(bytes: &'a [u8], at: usize, encoding: &'static Encoding) -> Sequences<'a> {
        Sequences {
            bytes,
            at,
            decoder: encoding.new_decoder_without_bom_handling(),
            ascii: encoding.is_ascii_compatible(),
            ended: false,
            broken: false,
            lf: line_end_bytes(encoding).1,
            block_end: at,
        }
    }

    /// Reads whole lines at once, which is many times faster than one sequence at a time, and
    /// skips them if `skip` says so of the length of their text. No sequence goes past a `\n`,
    /// not even one that cannot be read, so what follows can be read on its own.
    fn skip_block(&mut self, skip: impl FnOnce(usize) -> bool) -> Option<usize> {
        if self.at < self.block_end {
            return None;
        }
        let rest = &self.bytes[self.at..];
        let rest = &rest[..rest.len().min(BLOCK)];
        let lines = rest.chunks(self.lf.len()).rposition(|unit| unit == self.lf);
        let Some(last) = lines else {
            self.block_end = self.at + rest.len();
            return None;
        };
        let block = &rest[..(last + 1) * self.lf.len()];
        self.block_end = self.at + block.len();
        let (text, errors) = self.decoder.encoding().decode_without_bom_handling(block);
        let length = utf16_length(&text) - text.matches("\r\n").count();
        if !skip(length) {
            return None;
        }
        self.broken |= errors;
        self.at = self.block_end;
        Some(length)
    }

    /// Adds what the next sequence reads as to `text`; `false` at the end.
    fn read(&mut self, text: &mut String) -> bool {
        let before = text.len();
        // Between two sequences an ASCII byte is always itself.
        if let Some(byte) = self.bytes.get(self.at)
            && self.ascii
            && byte.is_ascii()
        {
            text.push(char::from(*byte));
            self.at += 1;
            return true;
        }
        text.reserve(ROOM);
        while text.len() == before && !self.ended {
            let next = self.bytes.get(self.at..=self.at).unwrap_or_default();
            self.ended = next.is_empty();
            let (_, _, errors) = self.decoder.decode_to_string(next, text, self.ended);
            if errors {
                // The decoder may hold on to a byte it could not use, so from here on only it can
                // say what the bytes read as.
                self.broken = true;
                self.ascii = false;
                self.block_end = usize::MAX;
            }
            self.at += next.len();
        }
        text.len() > before
    }
}

/// `\r` and `\n` in `encoding`.
fn line_end_bytes(encoding: &'static Encoding) -> (&'static [u8], &'static [u8]) {
    if encoding == UTF_16LE {
        (b"\r\0", b"\n\0")
    } else if encoding == UTF_16BE {
        (b"\0\r", b"\0\n")
    } else {
        (b"\r", b"\n")
    }
}

/// The file being written.
struct Output {
    bytes: Vec<u8>,
    /// `bytes` started as a byte order mark.
    marked: bool,
    /// How much text is in `bytes`; [`Output::copy`] leaves it to its caller.
    position: usize,
    /// What the bytes given to [`Output::copy`] are in.
    source: &'static Encoding,
    encoding: &'static Encoding,
    eol: Eol,
    encoder: Encoder,
    decoder: Decoder,
    read_back: String,
}

impl Output {
    fn new(
        source: &'static Encoding,
        encoding: &'static Encoding,
        eol: Eol,
        mark: &[u8],
    ) -> Output {
        Output {
            bytes: mark.to_vec(),
            marked: !mark.is_empty(),
            position: 0,
            source,
            encoding,
            eol,
            encoder: encoding.new_encoder(),
            decoder: encoding.new_decoder_without_bom_handling(),
            read_back: String::with_capacity(ROOM),
        }
    }

    /// The part of the old file between two changes, which ends at `position` of the new text.
    fn keep(
        &mut self,
        old: &[u8],
        from: &Spot,
        to: &Spot,
        position: usize,
    ) -> Result<(), ApplyError> {
        if from.end > to.start {
            // Both are inside the same sequence.
            return self.write(&from.tail[..from.tail.len() - to.tail.len()]);
        }
        self.write(&from.tail)?;
        self.copy(&old[from.end..to.start]);
        self.position = position - utf16_length(&to.head);
        self.write(&to.head)
    }

    /// Part of the old file, its line ends as they are.
    fn copy(&mut self, bytes: &[u8]) {
        if self.source == self.encoding {
            self.append(bytes);
        } else {
            // The other encoding is only ever UTF-8.
            let (text, _) = self.source.decode_without_bom_handling(bytes);
            self.append(text.as_bytes());
        }
    }

    fn append(&mut self, bytes: &[u8]) {
        let (_, lf) = line_end_bytes(self.encoding);
        if bytes.starts_with(lf) {
            self.part_line_ends();
        }
        self.bytes.extend_from_slice(bytes);
    }

    fn write(&mut self, text: &str) -> Result<(), ApplyError> {
        if text.starts_with('\n') && self.eol == Eol::Lf {
            self.part_line_ends();
        }
        for ch in text.chars() {
            if !self.write_char(ch) {
                return Err(ApplyError::Unencodable {
                    ch,
                    at: self.position,
                });
            }
            self.position += ch.len_utf16();
        }
        Ok(())
    }

    fn finish(self) -> Result<Vec<u8>, ApplyError> {
        if !self.marked && mark_length(&self.bytes, self.encoding) > 0 {
            // The first character would be read as a byte order mark.
            return Err(ApplyError::Unencodable {
                ch: '\u{feff}',
                at: 0,
            });
        }
        Ok(self.bytes)
    }

    /// Call before a `\n`: a lone `\r` at the end would become one line end with it.
    fn part_line_ends(&mut self) {
        let (cr, lf) = line_end_bytes(self.encoding);
        if !self.bytes.ends_with(cr) {
            return;
        }
        match self.eol {
            Eol::Crlf => self.bytes.extend_from_slice(lf),
            Eol::Lf => {
                // Every `\r` of a run: the one before would join the `\n` this one becomes.
                let mut start = self.bytes.len();
                while self.bytes[..start].ends_with(cr) {
                    start -= cr.len();
                    self.bytes[start..start + lf.len()].copy_from_slice(lf);
                }
            }
        }
    }

    /// `false` when `ch` would not read back as itself.
    fn write_char(&mut self, ch: char) -> bool {
        let (cr, lf) = line_end_bytes(self.encoding);
        if ch == '\n' {
            if self.eol == Eol::Crlf {
                self.bytes.extend_from_slice(cr);
            }
            self.bytes.extend_from_slice(lf);
        } else if self.encoding == UTF_16LE {
            for unit in ch.encode_utf16(&mut [0; 2]) {
                self.bytes.extend_from_slice(&unit.to_le_bytes());
            }
        } else if self.encoding == UTF_16BE {
            for unit in ch.encode_utf16(&mut [0; 2]) {
                self.bytes.extend_from_slice(&unit.to_be_bytes());
            }
        } else if ch.is_ascii() || self.encoding == UTF_8 {
            let mut buffer = [0; 4];
            self.bytes
                .extend_from_slice(ch.encode_utf8(&mut buffer).as_bytes());
        } else {
            return self.write_legacy(ch);
        }
        true
    }

    fn write_legacy(&mut self, ch: char) -> bool {
        let mut encoded = [0; 16];
        let (result, _, length) = self.encoder.encode_from_utf8_without_replacement(
            ch.encode_utf8(&mut [0; 4]),
            &mut encoded,
            false,
        );
        if result != EncoderResult::InputEmpty {
            return false;
        }
        let encoded = &encoded[..length];
        // Shift_JIS and EUC-JP write `¥`, `‾` and `−` as other characters without an error.
        self.read_back.clear();
        let _ = self
            .decoder
            .decode_to_string(encoded, &mut self.read_back, false);
        self.bytes.extend_from_slice(encoded);
        self.read_back.chars().eq([ch])
    }
}

/// The text of `bytes` with `changes`; `None` when they are past its end.
fn changed(bytes: &[u8], encoding: &'static Encoding, changes: &[Change]) -> Option<String> {
    let old: Vec<u16> = decode(bytes, Some(encoding.name()))
        .text
        .encode_utf16()
        .collect();
    let mut new = Vec::with_capacity(old.len());
    let mut kept_from = 0;
    for change in changes {
        new.extend_from_slice(old.get(kept_from..change.from)?);
        new.extend(one_line_end(&change.insert).encode_utf16());
        kept_from = change.to;
    }
    new.extend_from_slice(old.get(kept_from..)?);
    Some(String::from_utf16_lossy(&new))
}

fn reads_as(bytes: &[u8], encoding: &'static Encoding, text: &str) -> Result<(), ApplyError> {
    let read = decode(bytes, Some(encoding.name())).text;
    let mut read = read.chars();
    let mut at = 0;
    for ch in text.chars() {
        if read.next() != Some(ch) {
            return Err(ApplyError::Unencodable { ch, at });
        }
        at += ch.len_utf16();
    }
    match read.next() {
        Some(ch) => Err(ApplyError::Unencodable { ch, at }),
        None => Ok(()),
    }
}
