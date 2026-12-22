use super::*;

const UTF16LE: &str = "utf-16le";
const UTF16BE: &str = "utf-16be";

/// `text` in `encoding`, without a byte order mark and with its line ends as they are.
fn bytes_in(encoding: &str, text: &str) -> Vec<u8> {
    match encoding {
        UTF16LE => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        UTF16BE => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        _ => {
            let encoding = Encoding::for_label(encoding.as_bytes()).unwrap();
            let (bytes, _, unmappable) = encoding.encode(text);
            assert!(!unmappable, "{text:?} in {}", encoding.name());
            bytes.into_owned()
        }
    }
}

fn joined(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

#[test]
fn decodes_each_encoding() {
    for (label, name, text) in [
        ("UTF-8", "utf-8", "héllo 中文 😀"),
        ("Big5", "big5", "今天天氣很好"),
        ("gb2312", "gbk", "今天天气很好"),
        ("GB18030", "gb18030", "天气 😀"),
        ("Shift_JIS", "shift_jis", "こんにちは ｱ 漢字"),
        ("EUC-JP", "euc-jp", "こんにちは ｱ 漢字"),
        ("EUC-KR", "euc-kr", "안녕하세요"),
        ("latin1", "windows-1252", "café €"),
        ("UTF-16LE", UTF16LE, "中 a 😀"),
        ("UTF-16BE", UTF16BE, "中 a 😀"),
    ] {
        assert_eq!(
            decode(&bytes_in(name, text), Some(label)),
            Decoded {
                text: text.to_string(),
                encoding: name.to_string(),
                bom: false,
                eol: Eol::Lf,
                readable: true,
            }
        );
    }
}

#[test]
fn a_mark_is_kept_apart() {
    for (encoding, mark) in [
        ("utf-8", &b"\xEF\xBB\xBF"[..]),
        (UTF16LE, b"\xFF\xFE"),
        (UTF16BE, b"\xFE\xFF"),
    ] {
        let plain = bytes_in(encoding, "a中");
        let without = decode(&plain, Some(encoding));
        assert_eq!((without.text.as_str(), without.bom), ("a中", false));
        let marked = joined(&[mark, &plain]);
        for given in [Some(encoding), None] {
            let with = decode(&marked, given);
            assert_eq!((with.text.as_str(), with.bom), ("a中", true));
            assert_eq!(with.encoding, encoding);
        }
    }
    let big5 = decode(b"\xEF\xBB\xBF\xA4\xA4", Some("big5"));
    assert_eq!((big5.encoding.as_str(), big5.bom), ("big5", false));
    assert!(!big5.text.is_empty());
}

#[test]
fn line_ends_become_one() {
    assert_eq!(decode(b"a\r\nb\nc\rd", None).text, "a\nb\nc\nd");
    for (bytes, eol) in [
        (&b"a\r\nb\r\nc\n"[..], Eol::Crlf),
        (b"a\r\nb\n", Eol::Lf),
        (b"a\r\nb\nc\n", Eol::Lf),
        (b"a", Eol::Lf),
        (b"a\rb\rc\rd\r", Eol::Lf),
        (b"\r\r\r\r\r\n", Eol::Crlf),
        (b"a\rb\rc\rd\r\ne\n", Eol::Lf),
    ] {
        assert_eq!(decode(bytes, None).eol, eol, "{bytes:?}");
    }
}

#[test]
fn guesses_as_the_viewer_does() {
    let chinese = "今天天氣很好，我們一起去公園散步。".repeat(10);
    let big5 = bytes_in("big5", &chinese);
    let late = joined(&[&vec![b'a'; ENCODING_SAMPLE], &big5]);
    // The sample ends inside a character: not an error while the file goes on.
    let cut = joined(&[&vec![b'a'; ENCODING_SAMPLE - 1], chinese.as_bytes()]);
    for bytes in [
        &b""[..],
        b"plain",
        chinese.as_bytes(),
        &big5,
        &late,
        &cut,
        b"\xFF\xFEa\0",
    ] {
        let sample = &bytes[..bytes.len().min(ENCODING_SAMPLE)];
        let viewer = sniff(sample, bytes.len() <= ENCODING_SAMPLE).1;
        assert_eq!(Some(decode(bytes, None).encoding), viewer);
        assert_eq!(Some(decode(bytes, Some("no-such")).encoding), viewer);
    }
    assert_eq!(decode(&big5, None).text, chinese);
    let late = decode(&late, None);
    assert_eq!((late.encoding.as_str(), late.readable), ("utf-8", false));
    assert!(decode(&cut, None).readable);
}

#[test]
fn what_cannot_be_read_is_said_so() {
    let wrong = decode(&bytes_in("big5", "今天天氣"), Some("utf-8"));
    assert!(!wrong.readable);
    assert!(wrong.text.contains('\u{fffd}'));
    for encoding in ["utf-8", "big5", "gb18030", "euc-jp", UTF16LE, UTF16BE] {
        let whole = bytes_in(encoding, "a中");
        assert!(decode(&whole, Some(encoding)).readable);
        let cut = decode(&whole[..whole.len() - 1], Some(encoding));
        assert!(!cut.readable, "{encoding}");
    }
    for encoding in [None, Some("big5"), Some(UTF16LE)] {
        let empty = decode(b"", encoding);
        assert_eq!((empty.text.as_str(), empty.readable), ("", true));
    }
}

fn change(from: usize, to: usize, insert: &str) -> Change {
    Change {
        from,
        to,
        insert: insert.to_string(),
    }
}

fn unencodable(ch: char, at: usize) -> Result<Vec<u8>, ApplyError> {
    Err(ApplyError::Unencodable { ch, at })
}

/// The position of `needle` in the text of `bytes`.
fn position(bytes: &[u8], encoding: &str, needle: &str) -> usize {
    let text = decode(bytes, Some(encoding)).text;
    utf16_length(&text[..text.find(needle).unwrap()])
}

#[test]
fn only_the_changed_bytes_differ() {
    let before = bytes_in("big5", "今天天氣很好\r\n我們一起去公");
    let after = bytes_in("big5", "散步。\r\n路上看見\r\n");
    let old = joined(&[&before, &bytes_in("big5", "園"), &after]);
    let at = position(&old, "big5", "園");
    let new = apply(&old, "big5", Eol::Crlf, &[change(at, at + 1, "車站")]).unwrap();
    assert_eq!(new, joined(&[&before, &bytes_in("big5", "車站"), &after]));
}

#[test]
fn untouched_spellings_stay() {
    let old = joined(&[
        b"\xA2\xA4\xF9\xF9",
        &bytes_in("big5", "中"),
        b"\xA2\xA4\xF9\xF9",
    ]);
    assert_eq!(decode(&old, Some("big5")).text, "══中══");
    assert_eq!(
        apply(&old, "big5", Eol::Lf, &[change(2, 3, "文")]).unwrap(),
        joined(&[
            b"\xA2\xA4\xF9\xF9",
            &bytes_in("big5", "文"),
            b"\xA2\xA4\xF9\xF9"
        ])
    );
    let mixed = b"a\r\nb\nc\rX\rd\ne\r\n\r\r\n";
    let at = position(mixed, "utf-8", "X");
    assert_eq!(
        apply(mixed, "utf-8", Eol::Crlf, &[change(at, at + 1, "Y")]).unwrap(),
        b"a\r\nb\nc\rY\rd\ne\r\n\r\r\n"
    );
}

#[test]
fn new_lines_follow_the_file() {
    let add = [change(1, 1, "x\ny\r\nz\r")];
    assert_eq!(
        apply(b"ab", "utf-8", Eol::Crlf, &add).unwrap(),
        b"ax\r\ny\r\nz\r\nb"
    );
    assert_eq!(
        apply(b"ab", "utf-8", Eol::Lf, &add).unwrap(),
        b"ax\ny\nz\nb"
    );
    for encoding in [UTF16LE, UTF16BE] {
        assert_eq!(
            apply(
                &bytes_in(encoding, "ab"),
                encoding,
                Eol::Crlf,
                &[change(1, 1, "\n")]
            )
            .unwrap(),
            bytes_in(encoding, "a\r\nb")
        );
    }
    assert_eq!(
        apply(b"a\r\nb\r\n", "utf-8", Eol::Crlf, &[change(1, 2, "")]).unwrap(),
        b"ab\r\n"
    );
}

#[test]
fn a_seam_never_joins_two_line_ends() {
    for (old, eol, change, new) in [
        ("a\rXb", Eol::Lf, change(2, 3, "\n"), "a\n\nb"),
        ("a\rX\nb", Eol::Lf, change(2, 3, ""), "a\n\nb"),
        ("a\rX\nb", Eol::Crlf, change(2, 3, ""), "a\r\n\nb"),
        // These do not join, so the `\r` stays.
        ("a\rXb", Eol::Crlf, change(2, 3, "\n"), "a\r\r\nb"),
        ("a\rX\rb", Eol::Lf, change(2, 3, ""), "a\r\rb"),
        // A `\r` that becomes `\n` must not join the one before it.
        ("a\r\rX\nb", Eol::Lf, change(3, 4, ""), "a\n\n\nb"),
        ("a\r\rX\nb", Eol::Crlf, change(3, 4, ""), "a\r\r\n\nb"),
    ] {
        for encoding in ["utf-8", "big5", UTF16LE, UTF16BE] {
            let new_bytes = apply(
                &bytes_in(encoding, old),
                encoding,
                eol,
                std::slice::from_ref(&change),
            )
            .unwrap();
            assert_eq!(new_bytes, bytes_in(encoding, new), "{old:?} in {encoding}");
        }
    }
    // The run of `\r` is put together by an earlier change.
    assert_eq!(
        apply(
            b"a\rX\rY\nb",
            "utf-8",
            Eol::Lf,
            &[change(2, 3, ""), change(4, 5, "")]
        )
        .unwrap(),
        b"a\n\n\nb"
    );
}

#[test]
fn positions_count_utf16_units() {
    for encoding in ["utf-8", "gb18030", UTF16LE] {
        assert_eq!(
            apply(
                &bytes_in(encoding, "😀a中b"),
                encoding,
                Eol::Lf,
                &[change(3, 4, "文")]
            )
            .unwrap(),
            bytes_in(encoding, "😀a文b"),
            "{encoding}"
        );
    }
}

#[test]
fn a_pair_in_one_sequence() {
    let pair = b"\x88\x62";
    assert_eq!(decode(pair, Some("big5")).text, "Ê\u{304}");
    let edit = |changes: &[Change]| apply(pair, "big5", Eol::Lf, changes);
    assert_eq!(edit(&[change(1, 1, "x")]), unencodable('Ê', 0));
    assert_eq!(edit(&[change(1, 2, "")]), unencodable('Ê', 0));
    assert_eq!(edit(&[change(0, 1, "")]), unencodable('\u{304}', 0));
    assert_eq!(edit(&[change(0, 2, "")]).unwrap(), b"");
    assert_eq!(
        edit(&[change(0, 1, "a"), change(1, 2, "b")]).unwrap(),
        b"ab"
    );
    assert_eq!(
        edit(&[change(0, 0, "a"), change(2, 2, "b")]).unwrap(),
        b"a\x88\x62b"
    );
    // Both changes leave the character between them.
    assert_eq!(
        edit(&[change(0, 1, "a"), change(1, 1, "b"), change(2, 2, "c")]),
        unencodable('\u{304}', 2)
    );
}

#[test]
fn what_does_not_come_back_is_refused() {
    let old = bytes_in("big5", "今天天氣很好");
    assert_eq!(
        apply(&old, "big5", Eol::Lf, &[change(5, 5, "ab😀")]),
        unencodable('😀', 7)
    );
    // The position is in the changed text.
    assert_eq!(
        apply(
            &old,
            "big5",
            Eol::Lf,
            &[change(0, 2, "abc"), change(3, 4, "\n"), change(5, 5, "😀")]
        ),
        unencodable('😀', 6)
    );
    for ch in ['¥', '‾', '−'] {
        assert_eq!(
            apply(
                b"ab",
                "shift_jis",
                Eol::Lf,
                &[change(1, 1, &ch.to_string())]
            ),
            unencodable(ch, 1)
        );
    }
    for ch in ['¥', '‾'] {
        assert_eq!(
            apply(b"", "euc-jp", Eol::Lf, &[change(0, 0, &ch.to_string())]),
            unencodable(ch, 0)
        );
    }
    for (encoding, text) in [("windows-1252", "é"), ("gb18030", "😀")] {
        assert_eq!(
            apply(b"ab", encoding, Eol::Lf, &[change(1, 1, text)]).unwrap(),
            joined(&[b"a", &bytes_in(encoding, text), b"b"])
        );
    }
}

#[test]
fn bad_changes() {
    let old = "ab😀cd".as_bytes();
    for changes in [
        vec![change(0, 2, ""), change(1, 5, "")],
        vec![change(4, 5, ""), change(0, 1, "")],
        vec![change(0, 7, "")],
        vec![change(7, 7, "x")],
        vec![change(usize::MAX, usize::MAX, "x")],
        vec![change(2, 1, "")],
        vec![change(3, 3, "x")],
        vec![change(2, 3, "")],
        vec![change(3, 4, "")],
    ] {
        assert_eq!(
            apply(old, "utf-8", Eol::Lf, &changes),
            Err(ApplyError::BadChanges),
            "{changes:?}"
        );
    }
    assert_eq!(
        apply(
            old,
            "utf-8",
            Eol::Lf,
            &[change(0, 1, "x"), change(1, 2, "y"), change(6, 6, "z")]
        )
        .unwrap(),
        "xy😀cdz".as_bytes()
    );
    for (bytes, encoding) in [
        (&b"a\r\n\r\xA2\xA4\xF9\xF9"[..], "big5"),
        (b"\xEF\xBB\xBFa\r", "utf-8"),
        (b"\xFF\xE4", "utf-8"),
        (b"", UTF16LE),
    ] {
        assert_eq!(apply(bytes, encoding, Eol::Lf, &[]).unwrap(), bytes);
    }
}

#[test]
fn encodings_that_cannot_be_written() {
    for encoding in [
        "iso-2022-jp",
        "replacement",
        "x-user-defined",
        "no-such",
        "",
    ] {
        for changes in [vec![], vec![change(0, 0, "a")]] {
            assert_eq!(
                apply(b"a", encoding, Eol::Lf, &changes),
                Err(ApplyError::BadEncoding),
                "{encoding}"
            );
        }
    }
}

#[test]
fn a_mark_typed_at_the_start() {
    for encoding in ["utf-8", UTF16LE, UTF16BE] {
        let typed = [change(0, 0, "\u{feff}")];
        assert_eq!(
            apply(&bytes_in(encoding, "ab"), encoding, Eol::Lf, &typed),
            unencodable('\u{feff}', 0)
        );
        let old = bytes_in(encoding, "a\u{feff}b");
        assert_eq!(
            apply(&old, encoding, Eol::Lf, &[change(0, 1, "")]),
            unencodable('\u{feff}', 0)
        );
        // After a real mark it is a character like any other.
        let mark = bytes_in(encoding, "\u{feff}");
        assert_eq!(
            apply(&mark, encoding, Eol::Lf, &typed).unwrap(),
            joined(&[&mark, &mark])
        );
    }
}

/// SplitMix64: the same numbers for a seed on every machine and version.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % limit as u64) as usize
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.below(from.len())]
    }

    /// Up to three changes to a text of `units`, none inside a surrogate pair.
    fn changes(&mut self, units: &[u16], alphabet: &[&str]) -> Vec<Change> {
        let count = 1 + self.below(3);
        let mut ends: Vec<usize> = (0..count * 2)
            .map(|_| {
                let at = self.below(units.len() + 1);
                let inside = units.get(at).is_some_and(|u| (0xDC00..0xE000).contains(u));
                at - usize::from(inside)
            })
            .collect();
        ends.sort_unstable();
        ends.as_chunks()
            .0
            .iter()
            .map(|&[from, to]| {
                let insert: String = (0..self.below(4)).map(|_| *self.pick(alphabet)).collect();
                change(from, to, &insert)
            })
            .collect()
    }
}

fn spliced(units: &[u16], changes: &[Change]) -> String {
    let mut units = units.to_vec();
    for change in changes.iter().rev() {
        units.splice(change.from..change.to, change.insert.encode_utf16());
    }
    String::from_utf16(&units).unwrap()
}

/// `bytes` without its line ends: a seam may rewrite those.
fn without_line_ends(bytes: &[u8], encoding: &str) -> Vec<u8> {
    let width = if encoding.starts_with("utf-16") { 2 } else { 1 };
    let ends = [bytes_in(encoding, "\r"), bytes_in(encoding, "\n")];
    bytes
        .chunks(width)
        .filter(|unit| !ends.iter().any(|end| end == unit))
        .flatten()
        .copied()
        .collect()
}

const ALPHABETS: [(&str, &[&str]); 10] = [
    ("utf-8", &["a", "é", "中", "😀", "\n", "\n"]),
    ("big5", &["a", "中", "功", "═", "\n", "\n"]),
    ("gbk", &["a", "中", "€", "\n", "\n"]),
    ("gb18030", &["a", "中", "é", "😀", "\n", "\n"]),
    ("shift_jis", &["a", "ソ", "ｱ", "漢", "\n", "\n"]),
    ("euc-jp", &["a", "ソ", "ｱ", "漢", "\n", "\n"]),
    ("euc-kr", &["a", "한", "글", "\n", "\n"]),
    ("windows-1252", &["a", "é", "€", "\n", "\n"]),
    (UTF16LE, &["a", "中", "\u{d0a}", "😀", "\n", "\n"]),
    (UTF16BE, &["a", "中", "\u{d0a}", "😀", "\n", "\n"]),
];

#[test]
fn random_edits_read_back() {
    let mut done = 0;
    for seed in 0..4000 {
        let mut random = Random(seed);
        let (encoding, alphabet) = *random.pick(&ALPHABETS);
        let eol = *random.pick(&[Eol::Lf, Eol::Crlf]);

        // Each sequence of the file: its bytes, and where its text starts and ends.
        let mut file = Vec::new();
        if encoding.starts_with("utf") && random.below(2) == 0 {
            file.extend(bytes_in(encoding, "\u{feff}"));
        }
        let mark = file.len();
        let mut pairs = Vec::new();
        let mut starts = vec![mark];
        let mut raw = String::new();
        for _ in 0..random.below(14) {
            let kind = random.below(8);
            let (bytes, text) = match kind {
                0 => (bytes_in(encoding, "\r\n"), "\r\n"),
                1 | 2 => (bytes_in(encoding, "\r"), "\r"),
                3 if encoding == "big5" => (b"\xA2\xA4".to_vec(), "═"),
                4 if encoding == "big5" => (b"\x88\x62".to_vec(), "Ê\u{304}"),
                // Three bytes, and one more character only the decoder knows.
                3 if encoding == "euc-jp" => (b"\x8F\xB0\xA2".to_vec(), "丂"),
                _ => {
                    let text = *random.pick(alphabet);
                    (bytes_in(encoding, text), text)
                }
            };
            let joins = raw.ends_with('\r') && text.starts_with('\n');
            file.extend(bytes);
            raw.push_str(text);
            if joins {
                *starts.last_mut().unwrap() = file.len();
                continue;
            }
            let units = if text == "\r\n" {
                1
            } else {
                utf16_length(text)
            };
            if text.starts_with('Ê') {
                pairs.push(starts.len());
            }
            starts.extend(vec![file.len(); units]);
        }
        let old = decode(&file, Some(encoding));
        assert!(old.readable);
        let units: Vec<u16> = old.text.encode_utf16().collect();
        assert_eq!(starts.len(), units.len() + 1);
        let changes = random.changes(&units, alphabet);
        let case = format!("seed {seed}: {encoding} {eol:?} {file:02X?} {changes:?}");

        let result = apply(&file, encoding, eol, &changes);
        // Half of a pair cannot be written, unless the other half is replaced too.
        let half_left = pairs.iter().any(|&middle| {
            let gone = |at: usize| changes.iter().any(|c| c.from <= at && at < c.to);
            let split = changes.iter().any(|c| c.from == middle || c.to == middle);
            split && !(gone(middle - 1) && gone(middle))
        });
        let new = match result {
            Err(ApplyError::Unencodable { ch, .. }) if half_left => {
                assert!(ch == 'Ê' || ch == '\u{304}', "{case}");
                continue;
            }
            other => other.unwrap_or_else(|e| panic!("{e:?} {case}")),
        };
        assert!(!half_left, "{case}");
        let read = decode(&new, Some(encoding));
        assert!(read.readable, "{case}");
        assert_eq!(read.bom, mark > 0, "{case}");
        assert_eq!(read.text, spliced(&units, &changes), "{case}");

        let mut expected = Vec::new();
        let mut seam = false;
        let (cr, lf) = (bytes_in(encoding, "\r"), bytes_in(encoding, "\n"));
        let mut add = |bytes: &[u8]| {
            seam |= expected.ends_with(&cr) && bytes.starts_with(&lf);
            expected.extend_from_slice(bytes);
        };
        let mut kept_from = 0;
        for change in &changes {
            add(&file[kept_from..starts[change.from]]);
            let insert = match eol {
                Eol::Lf => change.insert.clone(),
                Eol::Crlf => change.insert.replace('\n', "\r\n"),
            };
            add(&bytes_in(encoding, &insert));
            kept_from = starts[change.to];
        }
        add(&file[kept_from..]);
        if seam {
            assert_eq!(
                without_line_ends(&new, encoding),
                without_line_ends(&expected, encoding),
                "{case}"
            );
        } else {
            assert_eq!(new, expected, "{case}");
        }
        done += 1;
    }
    assert!(done >= 2000, "only {done} edits were made");
}

/// Bytes that cannot be read: an error, or what reads back as it should; never a panic.
#[test]
fn random_bytes_never_read_back_wrong() {
    const BYTES: &[u8] = b"a0\r\n\x81\x88\x62\x8F\xA1\xA4\xD8\xDC\xE4\xEF\xBB\xBF\xFE\xFF\0";
    let mut done = 0;
    for seed in 0..4000 {
        let mut random = Random(seed);
        let (encoding, alphabet) = *random.pick(&ALPHABETS);
        let file: Vec<u8> = (0..random.below(10)).map(|_| *random.pick(BYTES)).collect();
        let old = decode(&file, Some(encoding));
        let units: Vec<u16> = old.text.encode_utf16().collect();
        let changes = random.changes(&units, alphabet);
        if let Ok(new) = apply(&file, encoding, Eol::Lf, &changes) {
            assert_eq!(
                decode(&new, Some(encoding)).text,
                spliced(&units, &changes),
                "seed {seed}: {encoding} {file:02X?} {changes:?}"
            );
            done += usize::from(!old.readable);
        }
    }
    assert!(done >= 1000, "only {done} edits were made");
}

#[test]
fn a_big_file() {
    for encoding in ["utf-8", "big5"] {
        let line = bytes_in(encoding, "今天天氣很好 plain\r\n");
        let mut old = line.repeat(10 * 1024 * 1024 / line.len() + 1);
        let mut new = old.clone();
        old.extend(bytes_in(encoding, "中"));
        new.extend(bytes_in(encoding, "文"));
        let end = utf16_length(&decode(&old, Some(encoding)).text);
        let result = apply(&old, encoding, Eol::Crlf, &[change(end - 1, end, "文")]);
        // Not `assert_eq!`, which would print the files.
        assert!(result.unwrap() == new, "{encoding}");
    }
}

#[test]
fn edits_far_into_a_file() {
    // Three bytes a line, so some `\r\n` lies across every power of two.
    let lines = b"a\r\n".repeat(100_000);
    let changes = [
        change(0, 1, "x"),
        change(100_000, 100_001, "y"),
        change(199_998, 200_000, "z"),
    ];
    let mut new = lines.clone();
    new[0] = b'x';
    new[150_000] = b'y';
    new.truncate(299_997);
    new.push(b'z');
    assert!(apply(&lines, "utf-8", Eol::Crlf, &changes).unwrap() == new);

    let one_line = bytes_in("big5", &"中".repeat(100_000));
    let mut new = one_line.clone();
    new[199_998..].copy_from_slice(&bytes_in("big5", "文"));
    let changes = [change(99_999, 100_000, "文")];
    assert!(apply(&one_line, "big5", Eol::Lf, &changes).unwrap() == new);
    let past_the_end = [change(100_001, 100_001, "文")];
    assert!(apply(&one_line, "big5", Eol::Lf, &past_the_end) == Err(ApplyError::BadChanges));
}

#[test]
fn the_whole_file_in_utf8() {
    let old = bytes_in("big5", "今天\r\n天氣\n很\r好\r\n");
    let at = position(&old, "big5", "好");
    assert_eq!(
        convert_to_utf8(&old, "big5", Eol::Crlf, &[change(at, at, "😀\n")]).unwrap(),
        "今天\r\n天氣\n很\r😀\r\n好\r\n".as_bytes()
    );
    assert_eq!(
        convert_to_utf8(&old, "big5", Eol::Crlf, &[]).unwrap(),
        "今天\r\n天氣\n很\r好\r\n".as_bytes()
    );
    // A pair whose half Big5 cannot write.
    assert_eq!(
        convert_to_utf8(b"\x88\x62", "big5", Eol::Lf, &[change(1, 1, "¥")]).unwrap(),
        "Ê¥\u{304}".as_bytes()
    );
    assert_eq!(
        convert_to_utf8(b"\xA4\xA4\rX\n", "big5", Eol::Lf, &[change(2, 3, "")]).unwrap(),
        "中\n\n".as_bytes()
    );
    for encoding in ["utf-8", UTF16LE, UTF16BE] {
        let marked = bytes_in(encoding, "\u{feff}中\r\n😀");
        assert_eq!(
            convert_to_utf8(&marked, encoding, Eol::Crlf, &[change(1, 1, "a")]).unwrap(),
            "中a\r\n😀".as_bytes()
        );
        let twice = bytes_in(encoding, "\u{feff}\u{feff}a");
        assert_eq!(
            convert_to_utf8(&twice, encoding, Eol::Lf, &[]),
            unencodable('\u{feff}', 0)
        );
    }
    assert_eq!(
        convert_to_utf8(b"a", "utf-8", Eol::Lf, &[change(2, 2, "b")]),
        Err(ApplyError::BadChanges)
    );
    assert_eq!(
        convert_to_utf8(b"a", "no-such", Eol::Lf, &[]),
        Err(ApplyError::BadEncoding)
    );
}

#[test]
fn a_new_file_from_text() {
    for encoding in ["utf-8", "big5", UTF16LE, UTF16BE] {
        assert_eq!(
            create("中\na\n", encoding, false, Eol::Crlf).unwrap(),
            bytes_in(encoding, "中\r\na\r\n")
        );
        assert_eq!(
            create("中\na\n", encoding, false, Eol::Lf).unwrap(),
            bytes_in(encoding, "中\na\n")
        );
        assert_eq!(create("", encoding, false, Eol::Lf).unwrap(), b"");
    }
    for encoding in ["utf-8", UTF16LE, UTF16BE] {
        assert_eq!(
            create("中", encoding, true, Eol::Lf).unwrap(),
            bytes_in(encoding, "\u{feff}中")
        );
        assert_eq!(
            create("", encoding, true, Eol::Lf).unwrap(),
            bytes_in(encoding, "\u{feff}")
        );
        assert_eq!(
            create("\u{feff}a", encoding, false, Eol::Lf),
            unencodable('\u{feff}', 0)
        );
    }
    // Big5 has no mark.
    assert_eq!(create("a", "big5", true, Eol::Lf).unwrap(), b"a");
    assert_eq!(
        create("中\n¥", "shift_jis", false, Eol::Crlf),
        unencodable('¥', 2)
    );
    assert_eq!(create("a😀", "big5", false, Eol::Lf), unencodable('😀', 1));
    assert_eq!(
        create("a", "iso-2022-jp", false, Eol::Lf),
        Err(ApplyError::BadEncoding)
    );
}

/// A byte that cannot be read, around where one block ends and the next starts.
#[test]
fn unreadable_bytes_across_a_block() {
    for before in BLOCK - 4..=BLOCK {
        for (encoding, bad) in [
            ("utf-8", &b"\xE4\xE4\xB8\xAD\nb"[..]),
            ("utf-8", b"\xF0\x9F\xE4\xB8\xAD\r\nb"),
            ("gb18030", b"\x81\x30\x81\xA4\x81\x30\nb"),
        ] {
            let file = joined(&[&vec![b'a'; before], bad]);
            let length = utf16_length(&decode(&file, Some(encoding)).text);
            let insert = |at| apply(&file, encoding, Eol::Lf, &[change(at, at, "x")]);
            assert!(insert(length).unwrap() == joined(&[&file, b"x"]));
            for past in 1..4 {
                assert!(
                    insert(length + past) == Err(ApplyError::BadChanges),
                    "{before} {bad:02X?} {past}"
                );
            }
        }
    }
}
