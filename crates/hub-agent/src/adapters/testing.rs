//! What the tests of several adapters share.

use std::time::{Duration, Instant};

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
