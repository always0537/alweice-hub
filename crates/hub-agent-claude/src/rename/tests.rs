use std::io::Cursor;

use super::*;

struct CountsWrites {
    file: Cursor<Vec<u8>>,
    writes: usize,
}

impl Read for CountsWrites {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.file.read(buf)
    }
}

impl Seek for CountsWrites {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

impl Write for CountsWrites {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.writes += 1;
        self.file.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[test]
fn the_title_line_goes_out_in_one_write() {
    let line = r#"{"type":"custom-title","customTitle":"New","sessionId":"S1"}"#;
    for (before, after) in [
        ("", format!("{line}\n")),
        ("{}\n", format!("{{}}\n{line}\n")),
        ("{}", format!("{{}}\n{line}\n")),
    ] {
        let mut file = CountsWrites {
            file: Cursor::new(before.into()),
            writes: 0,
        };
        append_title(&mut file, "S1", "New").unwrap();
        assert_eq!(file.writes, 1, "{before:?}");
        assert_eq!(String::from_utf8(file.file.into_inner()).unwrap(), after);
    }
}
