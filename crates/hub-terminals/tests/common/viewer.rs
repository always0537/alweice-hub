use hub_base::testing::{Client, Socket, origin, read_message, try_connect_at};
use hub_terminals::screen::Screen;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use super::path_of;

const HISTORY_LINES: usize = 10_000;

#[derive(Debug, PartialEq)]
pub enum Got {
    Said(Value),
    Output(Vec<u8>),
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
}

impl Viewer {
    pub fn open(c: &Client, terminal: &Value, headers: &[(&str, &str)]) -> Viewer {
        let path = format!("{}/socket", path_of(terminal));
        let origin = origin(c);
        let headers = [headers, &[("Origin", origin.as_str())]].concat();
        let socket = try_connect_at(c, &path, &headers).unwrap();
        Viewer { socket }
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

    pub fn type_in(&mut self, data: &str) {
        self.input(data, true);
    }

    pub fn input(&mut self, data: &str, typed: bool) {
        self.say(json!({ "type": "input", "data": data, "typed": typed }));
    }

    pub fn next(&mut self) -> Got {
        match read_message(&mut self.socket).unwrap() {
            Message::Text(text) => Got::Said(serde_json::from_str(&text).unwrap()),
            Message::Binary(output) => Got::Output(output.to_vec()),
            other => panic!("unexpected {other:?}"),
        }
    }

    pub fn said(&mut self) -> Value {
        match self.next() {
            Got::Said(said) => said,
            Got::Output(output) => panic!("unexpected {}", String::from_utf8_lossy(&output)),
        }
    }

    pub fn page(&mut self) -> Page {
        let start = loop {
            if let Got::Said(said) = self.next() {
                break said;
            }
        };
        assert_eq!(start["type"], "screen", "{start}");
        assert_eq!(start.as_object().unwrap().len(), 4, "{start}");
        let side = |name: &str| u16::try_from(start[name].as_u64().unwrap()).unwrap();
        let mut pieces = Vec::new();
        let end = loop {
            match self.next() {
                Got::Output(piece) => pieces.push(piece),
                Got::Said(said) => break said,
            }
        };
        assert_eq!(end, json!({ "type": "screen-end" }));
        assert!(!pieces.is_empty());
        assert!(pieces.iter().all(|piece| piece.len() <= 64 * 1024));
        Page {
            cols: side("cols"),
            rows: side("rows"),
            mine: start["mine"].as_bool().unwrap(),
            drawing: pieces.concat(),
        }
    }

    pub fn output(&mut self, length: usize) -> Vec<u8> {
        let mut all = Vec::new();
        while all.len() < length {
            match self.next() {
                Got::Output(output) => all.extend(output),
                Got::Said(said) => panic!("unexpected {said}"),
            }
        }
        all
    }
}
