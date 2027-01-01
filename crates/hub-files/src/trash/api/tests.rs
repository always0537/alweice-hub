use hub_base::clock::Clock;
use hub_base::testing::while_writing;

use super::super::Reason;
use super::*;
use crate::rig::{Rig, body, browser, eventually};
use crate::trash::events::TRASH_EVENT;

async fn trashed(rig: &Rig, path: &Path) -> String {
    let trash = &rig.state.files.trash;
    trash.put(path, Reason::Deleted).await.unwrap()
}

async fn listed(rig: &Rig) -> Vec<Value> {
    let auth = browser();
    let answer = list_items(&rig.state, auth.as_deref(), &HeaderMap::new()).await;
    answer.unwrap()["items"].as_array().unwrap().clone()
}

async fn restored(rig: &Rig, id: &str) -> Value {
    let auth = browser();
    let asked = body(&json!({ "ids": [id] }));
    let answer = restore_items(&rig.state, auth.as_deref(), &HeaderMap::new(), asked).await;
    answer.unwrap()["items"][0].clone()
}

async fn removed(rig: &Rig, asked: Value, all: bool) -> Result<Value, ApiError> {
    let auth = browser();
    let headers = HeaderMap::new();
    forever(&rig.state, auth.as_deref(), &headers, body(&asked), all).await
}

#[tokio::test]
async fn the_list_is_newest_first() {
    let rig = Rig::new();
    let (first, second) = (rig.file("first.txt", b"12345"), rig.folder("second"));
    let a = trashed(&rig, &first).await;
    rig.clock.advance(10);
    let b = trashed(&rig, &second).await;
    let at = rig.clock.now() * 1000;
    let without_size = |mut item: Value| {
        let size = item.as_object_mut().unwrap().remove("size").unwrap();
        assert!(size.is_null() || size.is_u64(), "{size}");
        item
    };
    let items: Vec<Value> = listed(&rig).await.into_iter().map(without_size).collect();
    let expected = [
        json!({"id": b, "name": "second", "original": rig.normalized(&second),
               "kind": "dir", "at": at, "reason": "deleted"}),
        json!({"id": a, "name": "first.txt", "original": rig.normalized(&first),
               "kind": "file", "at": at - 10_000, "reason": "deleted"}),
    ];
    assert_eq!(items, expected);
    let size = || {
        let sql = "SELECT size FROM trash_items WHERE id = ?1";
        let read = rig
            .db()
            .query_row(sql, [&a], |r| r.get::<_, Option<i64>>(0));
        read.unwrap()
    };
    eventually(|| size() == Some(5)).await;
    assert_eq!(listed(&rig).await[1]["size"], 5);
}

#[tokio::test]
async fn a_replaced_item_is_listed_as_one() {
    let rig = Rig::new();
    trashed(&rig, &rig.file("a.txt", b"a")).await;
    rig.clock.advance(1);
    let old = rig.file("old.txt", b"old");
    let trash = &rig.state.files.trash;
    let id = trash.put(&old, Reason::Replaced).await.unwrap();
    let items = listed(&rig).await;
    assert_eq!(
        (&items[0]["id"], &items[0]["reason"]),
        (&json!(id), &json!("replaced"))
    );
}

#[tokio::test]
async fn the_list_leaves_out_what_is_30_days_old() {
    let rig = Rig::new();
    trashed(&rig, &rig.file("old.txt", b"x")).await;
    rig.clock.advance(30 * 86_400);
    assert_eq!(listed(&rig).await.len(), 1);
    rig.clock.advance(1);
    assert!(listed(&rig).await.is_empty());
    assert_eq!(rig.trashed_items(), 1);
}

#[tokio::test]
async fn restoring_makes_the_folders_again() {
    let rig = Rig::new();
    let file = rig.file("a/b/c.txt", b"c");
    let id = trashed(&rig, &file).await;
    fs::remove_dir_all(rig.home().join("a")).unwrap();
    assert_eq!(restored(&rig, &id).await["path"], rig.normalized(&file));
    assert_eq!(fs::read(&file).unwrap(), b"c");
}

#[cfg(unix)]
#[tokio::test]
async fn an_item_that_cannot_go_back_stays() {
    let rig = Rig::new();
    let file = rig.file("p/q/x.txt", b"x");
    let id = trashed(&rig, &file).await;
    let p = rig.home().join("p");
    fs::remove_dir(p.join("q")).unwrap();
    hub_platform::set_unix_mode(&p, 0o555).unwrap();
    let item = restored(&rig, &id).await;
    hub_platform::set_unix_mode(&p, 0o755).unwrap();
    assert_eq!(item["error"]["code"], "PERMISSION_DENIED", "{item}");
    let left = listed(&rig).await;
    assert_eq!((left.len(), &left[0]["id"]), (1, &json!(id)));
    assert!(rig.in_trash(&id).is_file());
}

async fn three_trashed(rig: &Rig) -> [String; 3] {
    rig.file("c/in/f", b"f");
    [
        trashed(rig, &rig.file("a.txt", b"x")).await,
        trashed(rig, &rig.file("b.txt", b"x")).await,
        trashed(rig, &rig.home().join("c")).await,
    ]
}

#[tokio::test]
async fn deleting_from_the_trash() {
    let rig = Rig::new();
    let ids = three_trashed(&rig).await;
    let before = rig.state.bus.seq();
    let missing = "01JF0000000000000000000000";
    let done = removed(&rig, json!({ "ids": [ids[0], missing] }), false).await;
    assert_eq!(done, Ok(json!({})));
    assert_eq!(rig.trashed_items(), 2);
    assert!(listed(&rig).await.iter().all(|item| item["id"] != ids[0]));
    eventually(|| !rig.in_trash(&ids[0]).exists()).await;
    assert!(rig.in_trash(&ids[1]).exists() && rig.in_trash(&ids[2]).exists());

    let mut told = rig.state.bus.subscribe(before, None);
    let event = loop {
        let event = told.next().await.unwrap();
        if event.kind == TRASH_EVENT {
            break event;
        }
    };
    assert_eq!((&event.session, &event.data), (&None, &json!({})));

    let e = removed(&rig, json!({"ids": "x"}), false).await.unwrap_err();
    assert_eq!((e.status.as_u16(), e.code), (400, "BAD_REQUEST"));
    assert_eq!(rig.trashed_items(), 2);
}

#[tokio::test]
async fn emptying_the_trash() {
    let rig = Rig::new();
    let ids = three_trashed(&rig).await;
    assert_eq!(removed(&rig, json!({}), true).await, Ok(json!({})));
    assert!(listed(&rig).await.is_empty());
    assert_eq!(rig.trashed_items(), 0);
    let left = || ids.iter().any(|id| rig.in_trash(id).exists());
    eventually(|| !left()).await;
}

#[tokio::test]
async fn the_trash_is_emptied_while_another_connection_writes() {
    let rig = Rig::new();
    trashed(&rig, &rig.file("a.txt", b"x")).await;
    assert_eq!(rig.trashed_items(), 1);
    let emptied = while_writing(&rig.data_dir(), removed(&rig, json!({}), true)).await;
    assert_eq!(emptied, Ok(json!({})));
    assert_eq!(rig.trashed_items(), 0);
}
