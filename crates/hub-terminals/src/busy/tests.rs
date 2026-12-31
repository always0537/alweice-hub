use hub_base::testing::wait_until;
use hub_platform::pty::Program;
use tokio::time::sleep;

use super::*;
use crate::terminals::tests::Hub;

const EVERY: Duration = Duration::from_secs(1);

#[tokio::test(start_paused = true)]
async fn it_looks_now_and_then_until_the_hub_closes() {
    let hub = Hub::new();
    let id = hub.create();
    hub.pty.opened()[0].set_programs(vec![Program {
        pid: 7,
        name: "node.exe".to_string(),
    }]);
    let (close, closing) = watch::channel(false);
    let looking = follow(&hub.terminals, EVERY, closing);
    let is_busy = || hub.find(&id)["busy"] == true;
    sleep(EVERY * 3 / 2).await;
    assert!(!is_busy());
    sleep(EVERY).await;
    assert!(is_busy());
    close.send_replace(true);
    looking.await.unwrap();

    let (_close, closing) = watch::channel(false);
    let looking = follow(&hub.terminals, EVERY, closing);
    let terminals = Arc::downgrade(&hub.terminals);
    drop(hub);
    wait_until("the terminals to be gone", || terminals.strong_count() == 0);
    looking.await.unwrap();
}
