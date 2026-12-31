use std::time::Duration;

use crate::Follower;
use crate::rig::Rig;
use crate::testing::{changed_rows, init, s, write};

#[tokio::test]
async fn the_root_is_found_through_a_folder_in_it() {
    let rig = Rig::new();
    let repo = rig.at("r");
    init(&repo);
    write(&repo, "sub/a.txt", "1\n");
    rig.folders.set_poll(Duration::from_millis(50));
    rig.folders.spawn();
    let follower = Follower::Session("s1".to_string());
    rig.folders.track(&follower, &repo.join("sub"));
    let root = rig.state.followed_root(s(&repo)).await.unwrap();
    assert_eq!(root.as_ref(), Some(&repo));
    let diff = rig.uncommitted(&repo, "sub/a.txt").await;
    assert_eq!(changed_rows(&diff), ["add 1"]);
}
