use std::time::Duration;

use tokio::sync::watch;

use super::Relays;

const GRACE: Duration = Duration::from_secs(5);

struct Fixture {
    relays: Relays,
    browsers: watch::Receiver<usize>,
    count: watch::Receiver<usize>,
}

impl Fixture {
    fn new() -> Fixture {
        let (browsers, browsers_rx) = watch::channel(0);
        let relays = Relays::new(browsers, GRACE);
        let count = relays.count();
        Fixture {
            relays,
            browsers: browsers_rx,
            count,
        }
    }

    fn browsers(&self) -> usize {
        *self.browsers.borrow()
    }

    fn relays(&self) -> usize {
        *self.count.borrow()
    }

    /// Whether `browsers` changed since this was last asked.
    fn browsers_changed(&mut self) -> bool {
        let changed = self.browsers.has_changed().unwrap();
        self.browsers.borrow_and_update();
        changed
    }
}

async fn sleep_ms(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

#[tokio::test(start_paused = true)]
async fn a_relay_back_within_the_grace_takes_its_browser_over() {
    // (a)
    let mut fx = Fixture::new();
    let mut guard = fx.relays.connect();
    guard.viewers(1);
    assert_eq!(fx.browsers(), 1);
    fx.browsers_changed();
    drop(guard);
    assert_eq!(fx.relays(), 0);
    sleep_ms(4_900).await;
    assert_eq!(fx.browsers(), 1);
    let guard = fx.relays.connect();
    assert_eq!(fx.relays(), 1);
    // The grace is over: past its 5 seconds the browser stays.
    sleep_ms(10_000).await;
    assert_eq!(fx.browsers(), 1);
    assert!(!fx.browsers_changed(), "the count moved");
    drop(guard);
    sleep_ms(5_001).await;
    assert_eq!(fx.browsers(), 0);
}

#[tokio::test(start_paused = true)]
async fn past_the_grace_the_browser_goes() {
    // (b)
    let fx = Fixture::new();
    let mut guard = fx.relays.connect();
    guard.viewers(3);
    drop(guard);
    sleep_ms(4_999).await;
    assert_eq!(fx.browsers(), 1);
    sleep_ms(2).await;
    assert_eq!(fx.browsers(), 0);
    assert_eq!(fx.relays(), 0);
}

#[tokio::test(start_paused = true)]
async fn one_of_two_ending_lets_its_browser_go_at_once() {
    // (c)
    let fx = Fixture::new();
    let mut a = fx.relays.connect();
    let mut b = fx.relays.connect();
    a.viewers(1);
    b.viewers(1);
    assert_eq!((fx.relays(), fx.browsers()), (2, 2));
    drop(a);
    assert_eq!((fx.relays(), fx.browsers()), (1, 1));
    sleep_ms(10_000).await;
    assert_eq!(fx.browsers(), 1);
    drop(b);
}

#[tokio::test(start_paused = true)]
async fn the_grace_starts_with_the_last() {
    // (d)
    let fx = Fixture::new();
    let mut a = fx.relays.connect();
    let mut b = fx.relays.connect();
    a.viewers(1);
    b.viewers(1);
    drop(a);
    assert_eq!((fx.relays(), fx.browsers()), (1, 1));
    sleep_ms(3_000).await;
    drop(b);
    assert_eq!((fx.relays(), fx.browsers()), (0, 1));
    sleep_ms(4_999).await;
    assert_eq!(fx.browsers(), 1);
    sleep_ms(2).await;
    assert_eq!(fx.browsers(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_relay_with_no_browser_only_starts_the_grace() {
    // (e)
    let mut fx = Fixture::new();
    let guard = fx.relays.connect();
    drop(guard);
    assert_eq!(fx.browsers(), 0);
    let guard = fx.relays.connect();
    assert_eq!(fx.browsers(), 0);
    assert!(!fx.browsers_changed());
    drop(guard);
}

#[tokio::test(start_paused = true)]
async fn a_relay_back_that_ends_at_once_starts_a_grace_of_its_own() {
    // (f)
    let mut fx = Fixture::new();
    let mut guard = fx.relays.connect();
    guard.viewers(1);
    drop(guard);
    fx.browsers_changed();
    sleep_ms(3_000).await;
    let guard = fx.relays.connect();
    assert_eq!((fx.relays(), fx.browsers()), (1, 1));
    drop(guard);
    assert_eq!((fx.relays(), fx.browsers()), (0, 1));
    // The first grace's 5 seconds end here: not this one's.
    sleep_ms(2_500).await;
    assert_eq!(fx.browsers(), 1);
    assert!(!fx.browsers_changed());
    sleep_ms(2_501).await;
    assert_eq!(fx.browsers(), 0);
}

#[tokio::test(start_paused = true)]
async fn viewers_take_one_browser_at_most() {
    let fx = Fixture::new();
    let mut guard = fx.relays.connect();
    guard.viewers(0);
    assert_eq!(fx.browsers(), 0);
    guard.viewers(1);
    guard.viewers(2);
    assert_eq!(fx.browsers(), 1);
    guard.viewers(0);
    assert_eq!(fx.browsers(), 0);
    guard.viewers(5);
    assert_eq!(fx.browsers(), 1);
    drop(guard);
}
