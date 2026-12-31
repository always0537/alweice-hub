use std::time::{Duration, Instant};

use hub_base::testing::{Client, Socket, origin, read_message, try_connect_at};
use hub_terminals::screen::Screen;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use super::path_of;

const HISTORY_LINES: usize = 10_000;
const ACK_EVERY: usize = 64 * 1024;
const LIMIT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq)]
pub enum Got {
    Said(Value),
    Output(Vec<u8>),
    Closed(u16),
}

pub struct Page {
    pub cols: u16,
    pub rows: u16,
    pub mine: bool,
    pub drawing: Vec<u8>,
}

impl Page {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.drawing).into_owned()
    }

    pub fn screen(&self) -> Screen {
        let mut screen = Screen::new(self.cols, self.rows, HISTORY_LINES);
        screen.feed(&self.drawing);
        screen
    }
}

pub struct Viewer {
    pub socket: Socket,
    pub beat: u64,
}

impl Viewer {
    pub fn open(c: &Client, terminal: &Value, headers: &[(&str, &str)]) -> Viewer {
        let mut viewer = Viewer::connect(c, terminal, headers);
        viewer.wait_for_beat(1);
        viewer
    }

    pub fn connect(c: &Client, terminal: &Value, headers: &[(&str, &str)]) -> Viewer {
        let path = format!("{}/socket", path_of(terminal));
        let origin = origin(c);
        let headers = [headers, &[("Origin", origin.as_str())]].concat();
        let socket = try_connect_at(c, &path, &headers).unwrap();
        Viewer { socket, beat: 0 }
    }

    pub fn wait_for_beat(&mut self, n: u64) {
        while self.beat < n {
            let got = self.read();
            assert!(self.is_beat(&got), "{got:?}");
        }
    }

    fn is_beat(&mut self, got: &Got) -> bool {
        match got {
            Got::Said(said) if said["type"] == "beat" => {
                let n = said["n"].as_u64().unwrap();
                assert_eq!(n, self.beat + 1);
                self.beat = n;
                true
            }
            _ => false,
        }
    }

    pub fn say(&mut self, message: Value) {
        self.say_text(&message.to_string());
    }

    pub fn say_text(&mut self, text: &str) {
        self.socket.send(Message::text(text)).unwrap();
    }

    pub fn size(&mut self, cols: u32, rows: u32) {
        self.say(json!({ "type": "size", "cols": cols, "rows": rows }));
    }

    pub fn claim(&mut self, cols: u32, rows: u32) {
        self.say(json!({ "type": "size", "cols": cols, "rows": rows, "claim": true }));
    }

    pub fn colors(&mut self, fg: &str, bg: &str) {
        self.say(json!({ "type": "colors", "fg": fg, "bg": bg }));
    }

    pub fn ack(&mut self, bytes: usize) {
        self.say(json!({ "type": "ack", "bytes": bytes }));
    }

    pub fn output_until_quiet(&mut self) -> Vec<u8> {
        let mut all = Vec::new();
        let mut quiet_beats = 0;
        while quiet_beats < 2 {
            let got = self.read();
            if self.is_beat(&got) {
                quiet_beats += 1;
                continue;
            }
            quiet_beats = 0;
            match got {
                Got::Output(output) => all.extend(output),
                got => panic!("unexpected {got:?}"),
            }
        }
        all
    }

    pub fn type_in(&mut self, data: &str) {
        self.input(data, true);
    }

    pub fn input(&mut self, data: &str, typed: bool) {
        self.say(json!({
            "type": "input",
            "data": data,
            "beat": self.beat,
            "typed": typed,
        }));
    }

    pub fn next(&mut self) -> Got {
        let deadline = Instant::now() + LIMIT;
        loop {
            assert!(Instant::now() < deadline, "only beats came");
            let got = self.read();
            if !self.is_beat(&got) {
                return got;
            }
        }
    }

    fn read(&mut self) -> Got {
        match read_message(&mut self.socket).unwrap() {
            Message::Text(text) => Got::Said(serde_json::from_str(&text).unwrap()),
            Message::Binary(output) => Got::Output(output.to_vec()),
            Message::Close(Some(frame)) => Got::Closed(frame.code.into()),
            other => panic!("unexpected {other:?}"),
        }
    }

    pub fn said(&mut self) -> Value {
        match self.next() {
            Got::Said(said) => said,
            got => panic!("unexpected {got:?}"),
        }
    }

    pub fn page(&mut self) -> Page {
        let mut page = self.page_start();
        self.finish(&mut page);
        page
    }

    pub fn page_start(&mut self) -> Page {
        let start = loop {
            match self.next() {
                Got::Said(said) => break said,
                Got::Output(_) => {}
                Got::Closed(code) => panic!("closed with {code}"),
            }
        };
        assert_eq!(start["type"], "screen", "{start}");
        assert_eq!(start.as_object().unwrap().len(), 4, "{start}");
        let side = |name: &str| u16::try_from(start[name].as_u64().unwrap()).unwrap();
        Page {
            cols: side("cols"),
            rows: side("rows"),
            mine: start["mine"].as_bool().unwrap(),
            drawing: Vec::new(),
        }
    }

    pub fn finish(&mut self, page: &mut Page) {
        let mut unacked = page.drawing.len();
        let mut pieces = 0;
        loop {
            if unacked >= ACK_EVERY {
                self.ack(unacked);
                unacked = 0;
            }
            match self.next() {
                Got::Output(piece) => {
                    assert!(piece.len() <= 64 * 1024);
                    unacked += piece.len();
                    pieces += 1;
                    page.drawing.extend(piece);
                }
                Got::Said(end) => {
                    assert_eq!(end, json!({ "type": "screen-end" }));
                    assert!(pieces > 0);
                    return;
                }
                Got::Closed(code) => panic!("closed with {code}"),
            }
        }
    }

    pub fn until_next_beat(&mut self) -> Vec<Got> {
        let mut all = Vec::new();
        loop {
            let got = self.read();
            if self.is_beat(&got) {
                return all;
            }
            all.push(got);
        }
    }

    pub fn output(&mut self, length: usize) -> Vec<u8> {
        let mut all = Vec::new();
        while all.len() < length {
            match self.next() {
                Got::Output(output) => all.extend(output),
                got => panic!("unexpected {got:?}"),
            }
        }
        all
    }

    pub fn leave(mut self) {
        self.socket.close(None).unwrap();
        while read_message(&mut self.socket).is_ok() {}
    }

    pub fn closed(&mut self) -> (u16, Vec<u8>) {
        let mut before = Vec::new();
        loop {
            match self.next() {
                Got::Closed(code) => {
                    while read_message(&mut self.socket).is_ok() {}
                    return (code, before);
                }
                Got::Output(output) => before.extend(output),
                Got::Said(_) => {}
            }
        }
    }
}
