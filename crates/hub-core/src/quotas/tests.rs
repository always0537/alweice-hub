use std::time::Duration;

use super::IDLE_EVERY;
use crate::server::TestHooks;

#[test]
fn idle_is_fifteen_minutes() {
    assert_eq!(IDLE_EVERY, Duration::from_secs(900));
    assert_eq!(TestHooks::default().sessions.quota_idle(), IDLE_EVERY);
}
