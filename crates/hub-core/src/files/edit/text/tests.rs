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
