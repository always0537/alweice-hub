use std::time::Duration;

use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;

use super::{Ready, Relays};
use crate::sessions::{Notice, NoticeKind};

const GRACE: Duration = Duration::from_secs(5);

struct Fixture {
    relays: Relays,
    released: UnboundedReceiver<Vec<Ready>>,
    browsers: watch::Receiver<usize>,
    count: watch::Receiver<usize>,
}

impl Fixture {
    fn new() -> Fixture {
        let (browsers, browsers_rx) = watch::channel(0);
        let (relays, released) = Relays::new(browsers, GRACE);
        let count = relays.count();
        Fixture {
            relays,
            released,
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

    /// Nothing was released.
    fn nothing_released(&mut self) -> bool {
        self.released.try_recv().is_err()
    }
}

fn ready(session: &str) -> Ready {
    Ready {
        notice: Notice {
            session: session.to_string(),
            kind: NoticeKind::Done,
            owner: Some("self".to_string()),
        },
        title: format!("Title of {session}"),
    }
}

async fn sleep_ms(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

#[tokio::test(start_paused = true)]
async fn with_no_relay_every_notice_goes_out() {
    let fx = Fixture::new();
    assert_eq!(fx.relays.push_or_hold(ready("A")), Some(ready("A")));
    assert_eq!(fx.relays(), 0);
}

#[tokio::test(start_paused = true)]
async fn an_open_relay_pushes_instead() {
    let mut fx = Fixture::new();
    let guard = fx.relays.connect();
    assert_eq!(fx.relays(), 1);
    assert_eq!(fx.relays.push_or_hold(ready("A")), None);
    drop(guard);
    sleep_ms(10_000).await;
    // Not held: dropped.
    assert!(fx.nothing_released());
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
    assert_eq!(fx.relays.push_or_hold(ready("A")), None);
    sleep_ms(4_900).await;
    assert_eq!(fx.browsers(), 1);
    let guard = fx.relays.connect();
    assert_eq!(fx.relays(), 1);
    // The grace is over: past its 5 seconds nothing comes out, and the browser stays.
    sleep_ms(10_000).await;
    assert!(fx.nothing_released());
    assert_eq!(fx.browsers(), 1);
    assert!(!fx.browsers_changed(), "the count moved");
    drop(guard);
    sleep_ms(5_001).await;
    assert_eq!(fx.browsers(), 0);
}

#[tokio::test(start_paused = true)]
async fn past_the_grace_the_held_go_out_and_the_browser_goes() {
    // (b)
    let mut fx = Fixture::new();
    let mut guard = fx.relays.connect();
    guard.viewers(3);
    drop(guard);
    assert_eq!(fx.relays.push_or_hold(ready("A")), None);
    sleep_ms(1_000).await;
    assert_eq!(fx.relays.push_or_hold(ready("B")), None);
    sleep_ms(3_999).await;
    assert!(fx.nothing_released());
    assert_eq!(fx.browsers(), 1);
    sleep_ms(1).await;
    assert_eq!(fx.released.recv().await, Some(vec![ready("A"), ready("B")]));
    assert_eq!(fx.browsers(), 0);
    assert_eq!(fx.relays(), 0);
    // No relay now: straight out.
    assert_eq!(fx.relays.push_or_hold(ready("C")), Some(ready("C")));
}

#[tokio::test(start_paused = true)]
async fn one_of_two_ending_lets_its_browser_go_at_once() {
    // (c)
    let mut fx = Fixture::new();
    let mut a = fx.relays.connect();
    let mut b = fx.relays.connect();
    a.viewers(1);
    b.viewers(1);
    assert_eq!((fx.relays(), fx.browsers()), (2, 2));
    drop(a);
    assert_eq!((fx.relays(), fx.browsers()), (1, 1));
    // Still there: not held.
    assert_eq!(fx.relays.push_or_hold(ready("A")), None);
    sleep_ms(10_000).await;
    assert!(fx.nothing_released());
    assert_eq!(fx.browsers(), 1);
    drop(b);
}

#[tokio::test(start_paused = true)]
async fn the_grace_starts_with_the_last() {
    // (d)
    let mut fx = Fixture::new();
    let mut a = fx.relays.connect();
    let mut b = fx.relays.connect();
    a.viewers(1);
    b.viewers(1);
    drop(a);
    assert_eq!((fx.relays(), fx.browsers()), (1, 1));
    sleep_ms(3_000).await;
    drop(b);
    assert_eq!((fx.relays(), fx.browsers()), (0, 1));
    assert_eq!(fx.relays.push_or_hold(ready("A")), None);
    sleep_ms(4_999).await;
    assert_eq!(fx.browsers(), 1);
    assert!(fx.nothing_released());
    sleep_ms(1).await;
    assert_eq!(fx.released.recv().await, Some(vec![ready("A")]));
    assert_eq!(fx.browsers(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_relay_with_no_browser_only_starts_the_grace() {
    // (e)
    let mut fx = Fixture::new();
    let guard = fx.relays.connect();
    drop(guard);
    assert_eq!(fx.relays.push_or_hold(ready("A")), None);
    assert_eq!(fx.browsers(), 0);
    let guard = fx.relays.connect();
    assert_eq!(fx.browsers(), 0);
    assert!(!fx.browsers_changed());
    sleep_ms(10_000).await;
    assert!(fx.nothing_released());
    drop(guard);
}

#[tokio::test(start_paused = true)]
async fn a_relay_back_drops_what_was_held() {
    // (f)
    let mut fx = Fixture::new();
    drop(fx.relays.connect());
    assert_eq!(fx.relays.push_or_hold(ready("A")), None);
    assert_eq!(fx.relays.push_or_hold(ready("B")), None);
    let guard = fx.relays.connect();
    sleep_ms(10_000).await;
    assert!(fx.nothing_released());
    drop(guard);
    // A new grace: only what comes now.
    assert_eq!(fx.relays.push_or_hold(ready("C")), None);
    sleep_ms(5_000).await;
    assert_eq!(fx.released.recv().await, Some(vec![ready("C")]));
}

#[tokio::test(start_paused = true)]
async fn a_relay_back_that_ends_at_once_starts_a_grace_of_its_own() {
    // (g)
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
    assert_eq!(fx.relays.push_or_hold(ready("A")), None);
    // The first grace's 5 seconds end here: not this one's.
    sleep_ms(2_500).await;
    assert_eq!(fx.browsers(), 1);
    assert!(!fx.browsers_changed());
    assert!(fx.nothing_released());
    sleep_ms(2_500).await;
    assert_eq!(fx.released.recv().await, Some(vec![ready("A")]));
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
