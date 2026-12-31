use axum::extract::ws::Message;
use futures_util::{FutureExt, sink};
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::task::JoinHandle;
use tokio::time::advance;

use super::*;
use crate::db::EndReason;
use crate::display::Size;
use crate::display::tests::{display, print_over_a_mebibyte};
use crate::heard::understand;
use crate::hooks::Hooks;

struct Page {
    viewer: Arc<Viewer>,
    beats: Arc<Beats>,
    messages: UnboundedReceiver<Message>,
    sending: JoinHandle<()>,
}

impl Drop for Page {
    fn drop(&mut self) {
        self.sending.abort();
    }
}

impl Page {
    fn open(display: &Arc<Display>, is_owner: bool) -> Page {
        let hooks = Hooks::default();
        let viewer = display.join(is_owner);
        let beats = Arc::new(Beats::new(hooks.stale_after()));
        let (sent, messages) = unbounded_channel();
        let (display, watching, issued) = (display.clone(), viewer.clone(), beats.clone());
        let sending = tokio::spawn(async move {
            let mut sink = Box::pin(sink::unfold(sent, async |sent, message| {
                sent.send(message).map(|()| sent)
            }));
            tokio::select! {
                () = send_all(&mut sink, &display, &watching, &issued, hooks.beat_every()) => {}
                _ = show_without_a_size(&watching, hooks.first_size_wait()) => {}
            }
        });
        Page {
            viewer,
            beats,
            messages,
            sending,
        }
    }

    async fn said(&mut self) -> Value {
        match self.messages.recv().await.unwrap() {
            Message::Text(text) => serde_json::from_str(&text).unwrap(),
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_viewer_that_says_nothing_gets_the_screen() {
    let (display, pty) = display();
    let start = Instant::now();
    let mut page = Page::open(&display, true);
    assert_eq!(page.said().await, json!({ "type": "beat", "n": 1 }));
    let mut said = page.said().await;
    if said["type"] == "beat" {
        said = page.said().await;
    }
    assert_eq!(start.elapsed().as_secs(), 2);
    let screen = json!({ "type": "screen", "cols": 80, "rows": 24, "mine": false });
    assert_eq!(said, screen);
    assert_eq!(pty.sizes(), [(80, 24)]);
}

#[tokio::test(start_paused = true)]
async fn a_beat_comes_every_two_seconds() {
    let display = Arc::new(Display::without_screen(None));
    let mut page = Page::open(&display, false);
    let start = Instant::now();
    for n in 1..5 {
        assert_eq!(page.said().await, json!({ "type": "beat", "n": n }));
        assert_eq!(start.elapsed().as_secs(), 2 * (n - 1));
    }
}

#[tokio::test(start_paused = true)]
async fn after_a_restart_there_is_no_screen() {
    let display = Arc::new(Display::without_screen(Some(EndReason::HubStopped)));
    let mut page = Page::open(&display, false);
    assert_eq!(page.said().await["type"], "beat");
    let ended = json!({ "type": "ended", "reason": "hub-stopped" });
    assert_eq!(page.said().await, ended);
    assert_eq!(page.said().await["type"], "beat");
}

#[tokio::test(start_paused = true)]
async fn typing_while_a_big_screen_loads_is_kept() {
    const KIB: usize = 1024;
    let (display, _pty) = display();
    print_over_a_mebibyte(&display);
    let mut page = Page::open(&display, true);
    let size = Size {
        cols: 250,
        rows: 24,
    };
    display.sized(&page.viewer, size, false).unwrap();
    let start = Instant::now();
    let (mut beat, mut screens, mut drawing) = (0, 0, Vec::new());
    let mut is_loading = true;
    while is_loading {
        let before = beat;
        while beat < before + 2 {
            match page.messages.recv().await.unwrap() {
                Message::Binary(piece) => drawing.extend(piece),
                Message::Text(text) => {
                    let said: Value = serde_json::from_str(&text).unwrap();
                    match said["type"].as_str().unwrap() {
                        "beat" => beat = said["n"].as_u64().unwrap(),
                        "screen" => screens += 1,
                        "screen-end" => is_loading = false,
                        other => panic!("unexpected {other}"),
                    }
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        if before == 0 {
            assert!((64 * KIB..=128 * KIB).contains(&drawing.len()));
        }
        let key = json!({ "type": "input", "data": "x", "beat": beat, "typed": true });
        let heard = understand(&key.to_string(), &page.viewer, &page.beats);
        assert!(heard.is_some(), "dropped after {:?}", start.elapsed());
        page.viewer.acked(64 * KIB);
    }
    assert!(start.elapsed() > Hooks::default().stale_after());
    assert_eq!(screens, 1);
    let whole = display.join(false);
    display.page(&whole).unwrap();
    let mut whole_drawing = Vec::new();
    while let Some(ToSend::Output(piece)) = whole.next().now_or_never() {
        whole.acked(piece.len());
        whole_drawing.extend(piece);
    }
    assert!(whole_drawing.len() > KIB * KIB);
    assert!(drawing == whole_drawing);
    advance(Duration::from_millis(1)).await;
    assert!(page.messages.try_recv().is_err());
}
