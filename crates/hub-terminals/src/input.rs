use std::io::{self, Write};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const ANSWERS_WAITING: usize = 1024;

struct Written {
    bytes: Vec<u8>,
    _room: Option<OwnedSemaphorePermit>,
}

pub(crate) struct Input {
    waiting: Sender<Written>,
    room_for_answers: Arc<Semaphore>,
}

impl Input {
    pub(crate) fn to(writer: Box<dyn Write + Send>) -> io::Result<Input> {
        let (waiting, taken) = channel();
        thread::Builder::new()
            .name("terminal input".to_string())
            .spawn(move || write_all(writer, &taken))?;
        Ok(Input {
            waiting,
            room_for_answers: Arc::new(Semaphore::new(ANSWERS_WAITING)),
        })
    }

    pub(crate) fn answer(&self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        if let Ok(room) = self.room_for_answers.clone().try_acquire_owned() {
            let _ = self.waiting.send(Written {
                bytes,
                _room: Some(room),
            });
        }
    }

    pub(crate) fn typed(&self, bytes: Vec<u8>) {
        let _ = self.waiting.send(Written { bytes, _room: None });
    }
}

fn write_all(mut writer: Box<dyn Write + Send>, waiting: &Receiver<Written>) -> io::Result<()> {
    for written in waiting {
        writer.write_all(&written.bytes)?;
        writer.flush()?;
    }
    Ok(())
}
