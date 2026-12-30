use std::io::{self, ErrorKind, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread;

use crate::screen::Screen;
use crate::terminals::{SharedScreen, lock};

const READ_BYTES: usize = 64 * 1024;
const ANSWERS_WAITING: usize = 1024;

pub(crate) fn follow(
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    screen: SharedScreen,
    on_error: impl FnOnce(String) + Send + 'static,
) -> io::Result<()> {
    let (answers, waiting) = sync_channel(ANSWERS_WAITING);
    thread::Builder::new()
        .name("terminal input".to_string())
        .spawn(move || write_all(writer, &waiting))?;
    thread::Builder::new()
        .name("terminal output".to_string())
        .spawn(move || {
            let read = || read_all(reader, &screen, &answers);
            match catch_unwind(AssertUnwindSafe(read)) {
                Ok(Ok(())) => {}
                Ok(Err(e)) => on_error(e.to_string()),
                Err(_) => on_error("the screen failed".to_string()),
            }
        })?;
    Ok(())
}

fn read_all(
    mut reader: Box<dyn Read + Send>,
    screen: &Mutex<Screen>,
    answers: &SyncSender<Vec<u8>>,
) -> io::Result<()> {
    let mut buf = vec![0; READ_BYTES];
    loop {
        let read = match reader.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(read) => read,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let answer = lock(screen).feed(&buf[..read]);
        if !answer.is_empty() {
            let _ = answers.try_send(answer);
        }
    }
}

fn write_all(mut writer: Box<dyn Write + Send>, waiting: &Receiver<Vec<u8>>) -> io::Result<()> {
    for bytes in waiting {
        writer.write_all(&bytes)?;
        writer.flush()?;
    }
    Ok(())
}
