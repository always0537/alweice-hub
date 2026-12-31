use super::*;
use crate::rig::{Rig, body, browser, text};

async fn deleted(rig: &Rig, paths: &[&Path], forever: bool) -> Vec<Value> {
    let paths: Vec<String> = paths.iter().map(|path| text(path)).collect();
    let asked = body(&json!({"paths": paths, "forever": forever}));
    let auth = browser();
    let done = run(&rig.state, auth.as_deref(), &HeaderMap::new(), asked).await;
    done.unwrap()
}

#[tokio::test]
async fn forever_deletes_without_the_trash() {
    let rig = Rig::new();
    let file = rig.file("a.txt", b"a");
    let dir = rig.folder("dir");
    rig.file("dir/sub/b.txt", b"b");
    let done = deleted(&rig, &[&file, &dir], true).await;
    let told = [&file, &dir].map(|path| json!({"path": rig.normalized(path)}));
    assert_eq!(done, told);
    assert!(!file.exists() && !dir.exists());
    assert_eq!(rig.trashed_items(), 0);
    assert!(!rig.data_dir().join("trash").exists());
}

#[tokio::test]
async fn what_hub_needs_is_not_deleted_forever() {
    let rig = Rig::new();
    let hubs = rig.data_dir().join("hub.db");
    let gone = rig.home().join("gone");
    let done = deleted(&rig, &[&hubs, &gone], true).await;
    assert_eq!(done[0]["error"]["code"], "PATH_LOCKED");
    assert_eq!(done[1]["error"]["code"], "ITEM_GONE");
    assert!(hubs.is_file());
}

#[cfg(windows)]
#[tokio::test]
async fn a_file_another_program_holds_is_in_use() {
    let rig = Rig::new();
    let file = rig.file("open.txt", b"x");
    let held = crate::tests::held(&file, 0);
    let done = deleted(&rig, &[&file], false).await;
    drop(held);
    assert_eq!(done[0]["error"]["code"], "IN_USE", "{done:?}");
    assert!(file.is_file());
    assert_eq!(rig.trashed_items(), 0);
}
