//! `hub_core::push_testing` is there in `test-hooks` builds for the integration tests: a test
//! browser's keys have the shape a real subscription gives.

#![cfg(feature = "test-hooks")]

use hub_core::push_testing::TestBrowser;

#[test]
fn a_test_browser_has_push_keys() {
    let browser = TestBrowser::new();
    let p256dh = browser.p256dh();
    assert_eq!(p256dh.len(), 65);
    assert_eq!(p256dh[0], 0x04);
    assert_eq!(browser.auth().len(), 16);
    assert!(browser.decrypt(b"not a push message").is_err());
}
