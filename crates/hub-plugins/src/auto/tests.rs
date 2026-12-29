use super::*;
use crate::alone::{Alone, update};

/// Whether the unfinished update of the plugin is the Hub's own.
fn is_the_hubs(alone: &Alone, name: &str) -> bool {
    let tasks = alone.inner().lock().unfinished_tasks();
    let of_it = tasks.iter().find_map(|task| match task {
        Task::Update {
            plugin, is_auto, ..
        } if plugin == name => Some(*is_auto),
        _ => None,
    });
    of_it.expect("no update")
}

#[tokio::test]
async fn the_users_takes_the_place_of_a_waiting_one() {
    let alone = Alone::start(&["claude", "codex"]).await;
    let both = |text| [("jira", text), ("wiki", text)];
    alone.offer("c1", &both("1")).await;
    alone.install("jira").await;
    alone.install("wiki").await;
    alone.offer("c2", &both("2")).await;
    let plugins = &alone.plugins;

    let busy = alone.busy("jira").await;
    let jira = plugins.enqueue(update("jira", true)).unwrap();
    let wiki = plugins.enqueue(update("wiki", true)).unwrap();
    assert!(is_the_hubs(&alone, "jira") && is_the_hubs(&alone, "wiki"));
    assert_eq!(plugins.update("JIRA".into()).await.unwrap(), jira);
    assert!(!is_the_hubs(&alone, "jira"));
    // As when it was put in line between the two looks of a request.
    assert_eq!(plugins.enqueue(update("wiki", false)).unwrap(), wiki);
    assert!(!is_the_hubs(&alone, "wiki"));
    // One of the user's that waits is as good.
    assert_eq!(plugins.enqueue(update("jira", true)).unwrap(), jira);
    assert!(!is_the_hubs(&alone, "jira"));
    busy.add_permits(1);
    alone.settled().await;
    assert_eq!([alone.in_store("jira"), alone.in_store("wiki")], ["2", "2"]);

    // One that runs stays whose it is.
    for is_auto in [true, false] {
        let text = if is_auto { "3" } else { "4" };
        alone.offer(text, &both(text)).await;
        let held = alone.fake.hold("codex", "install_copy");
        let id = plugins.enqueue(update("jira", is_auto)).unwrap();
        let has_begun = || alone.fake.has_waited("codex", "install_copy");
        alone.until("the update", has_begun).await;
        assert_eq!(plugins.update("jira".into()).await.unwrap(), id);
        assert_eq!(plugins.enqueue(update("jira", true)).unwrap(), id);
        assert_eq!(is_the_hubs(&alone, "jira"), is_auto);
        held.add_permits(9);
        alone.settled().await;
        assert_eq!(alone.in_store("jira"), text);
    }
    plugins.shutdown().await;
}
