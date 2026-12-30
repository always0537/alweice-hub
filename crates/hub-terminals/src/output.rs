use std::io::{self, ErrorKind, Read};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::thread;

use crate::display::Display;

pub(crate) const READ_BYTES: usize = 64 * 1024;

pub(crate) fn follow(
    reader: Box<dyn Read + Send>,
    display: Arc<Display>,
    on_error: impl FnOnce(String) + Send + 'static,
) -> io::Result<()> {
    thread::Builder::new()
        .name("terminal output".to_string())
        .spawn(move || {
            let read = catch_unwind(AssertUnwindSafe(|| read_all(reader, &display)));
            display.output_is_over();
            match read {
                Ok(Ok(())) => {}
                Ok(Err(e)) => on_error(e.to_string()),
                Err(_) => on_error("the screen failed".to_string()),
            }
        })?;
    Ok(())
}

fn read_all(mut reader: Box<dyn Read + Send>, display: &Display) -> io::Result<()> {
    let mut buf = vec![0; READ_BYTES];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(read) => display.feed(&buf[..read]),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}
