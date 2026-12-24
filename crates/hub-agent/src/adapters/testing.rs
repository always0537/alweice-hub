//! What the tests of several adapters share.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::session::{Picture, Prompt, with_pictures};

/// Waits for every pid to be gone. The fakes sleep for 60 seconds or wait for stdin, so one
/// gone within 10 was ended.
pub async fn assert_gone(pids: &[u32]) {
    let platform = hub_platform::native();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let alive: Vec<_> = pids.iter().filter(|&&p| platform.is_alive(p)).collect();
        if alive.is_empty() {
            return;
        }
        assert!(Instant::now() < deadline, "still alive: {alive:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The line of the picture whose id is `n` (two hex digits) 32 times.
pub fn picture_line(n: &str) -> String {
    with_pictures("", &[picture_path(n)])
}

fn picture_path(n: &str) -> PathBuf {
    PathBuf::from(format!("/data/attachments/{}", picture_id(n)))
}

pub fn picture_id(n: &str) -> String {
    format!("{}.png", n.repeat(32))
}

/// `typed` with the pictures `01` (a PNG, content `AAAA`) and `02` (a JPEG, content `BBBB`).
pub fn with_two_pictures(typed: &str) -> Prompt {
    let picture = |media_type, base64: &str| Picture {
        media_type,
        base64: base64.into(),
    };
    Prompt {
        text: with_pictures(typed, &[picture_path("01"), picture_path("02")]),
        pictures: vec![picture("image/png", "AAAA"), picture("image/jpeg", "BBBB")],
    }
}
