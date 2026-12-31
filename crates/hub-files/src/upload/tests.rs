use serde_json::json;

use super::*;

fn body(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(map) => map,
        _ => unreachable!(),
    }
}

fn items(n: usize) -> Vec<Value> {
    (0..n)
        .map(|i| json!({"rel": format!("f{i}.txt"), "kind": "file", "size": 1}))
        .collect()
}

#[test]
fn a_plan_holds_at_most_5000_items() {
    let ok = parse_plan(&body(json!({"dest": "/x", "items": items(5000)}))).unwrap();
    assert_eq!(ok.items.len(), 5000);
    let e = parse_plan(&body(json!({"dest": "/x", "items": items(5001)}))).unwrap_err();
    assert_eq!(e.code, "BAD_REQUEST");
}

#[test]
fn a_plan_reads_each_item() {
    let plan = parse_plan(&body(json!({
        "dest": "/x",
        "items": [
            {"rel": "shots/a.png", "kind": "file", "size": 1024},
            {"rel": "empty", "kind": "dir", "size": 0},
        ],
    })))
    .unwrap();
    assert_eq!(plan.dest, "/x");
    assert_eq!(
        plan.items,
        vec![
            PlanItem {
                rel: "shots/a.png".into(),
                is_dir: false
            },
            PlanItem {
                rel: "empty".into(),
                is_dir: true
            },
        ]
    );
}

#[test]
fn a_bad_item_fails_the_plan() {
    for bad in [
        json!({"rel": "a//b", "kind": "file", "size": 1}),
        json!({"rel": "../x", "kind": "file", "size": 1}),
        json!({"rel": "a/./b", "kind": "file", "size": 1}),
        json!({"rel": "", "kind": "file", "size": 1}),
        json!({"rel": 1, "kind": "file", "size": 1}),
        json!({"kind": "file", "size": 1}),
        json!({"rel": "a", "kind": "link", "size": 1}),
        json!({"rel": "a", "size": 1}),
        json!({"rel": "a", "kind": "file", "size": -1}),
        json!({"rel": "a", "kind": "file", "size": 1.5}),
        json!({"rel": "a", "kind": "file"}),
        json!("a"),
    ] {
        let e = parse_plan(&body(json!({"dest": "/x", "items": [bad]}))).unwrap_err();
        assert_eq!(e.code, "BAD_REQUEST", "{bad}");
    }
    for bad in [
        json!({"items": []}),
        json!({"dest": 1, "items": []}),
        json!({"dest": "/x"}),
        json!({"dest": "/x", "items": {}}),
    ] {
        let e = parse_plan(&body(bad.clone())).unwrap_err();
        assert_eq!(e.code, "BAD_REQUEST", "{bad}");
    }
}

#[test]
fn paths_that_leave_the_folder_are_refused() {
    for rel in ["a", "a/b", "a b/.c", "..a/b.."] {
        assert!(rel_ok(rel), "{rel}");
    }
    for rel in ["", "/a", "a/", "a//b", ".", "..", "../x", "a/./b", "a/.."] {
        assert!(!rel_ok(rel), "{rel}");
    }
}

#[test]
fn every_part_of_a_target_is_made_usable() {
    assert_eq!(target(Os::Windows, "shots/a:b.png"), "shots/a_b.png");
    assert_eq!(target(Os::Windows, "CON/x."), "CON_/x_");
    assert_eq!(target(Os::Windows, "a?/b*/c"), "a_/b_/c");
    assert_eq!(target(Os::Linux, "shots/a:b.png"), "shots/a:b.png");
    assert_eq!(target(Os::Linux, "CON/x."), "CON/x.");
}

fn fed<F, Fut>(feed: F) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static
where
    F: FnOnce(tokio::sync::mpsc::Sender<io::Result<Bytes>>) -> Fut,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    tokio::spawn(feed(tx));
    let data = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|chunk| (chunk, rx))
    });
    idle_limited(Box::pin(data), IDLE, None)
}

#[tokio::test(start_paused = true)]
async fn data_within_a_minute_keeps_an_upload_going() {
    let data = fed(|tx| async move {
        for _ in 0..3 {
            tokio::time::sleep(Duration::from_secs(59)).await;
            tx.send(Ok(Bytes::from_static(b"abc"))).await.unwrap();
        }
    });
    let got: Vec<io::Result<Bytes>> = data.collect().await;
    assert_eq!(got.len(), 3);
    assert!(got.iter().all(Result::is_ok), "{got:?}");
}

#[tokio::test(start_paused = true)]
async fn a_minute_without_data_stops_an_upload() {
    let data = fed(|tx| async move {
        tx.send(Ok(Bytes::from_static(b"abc"))).await.unwrap();
        tokio::time::sleep(Duration::from_secs(600)).await;
        drop(tx);
    });
    let mut data = Box::pin(data);
    let start = tokio::time::Instant::now();
    assert!(data.next().await.unwrap().is_ok());
    let e = data.next().await.unwrap().unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::TimedOut);
    assert_eq!(start.elapsed(), IDLE);
}

#[tokio::test(start_paused = true)]
async fn a_throttled_upload_waits_after_each_chunk() {
    let data = futures_util::stream::iter(
        (0..3).map(|_| Ok::<_, io::Error>(Bytes::from_static(&[0u8; 100]))),
    );
    let start = tokio::time::Instant::now();
    let got: Vec<io::Result<Bytes>> = idle_limited(data, Duration::from_secs(1), Some(100))
        .collect()
        .await;
    assert_eq!(got.len(), 3);
    assert_eq!(start.elapsed(), Duration::from_secs(3));
}

mod placing {
    use super::*;
    use crate::rig::{Rig, browser, query, text, upload_headers};

    async fn put(
        rig: &Rig,
        path: &Path,
        more: &[(&str, &str)],
        content: &'static [u8],
    ) -> Result<Value, ApiError> {
        let path = text(path);
        let query = query(&[&[("path", path.as_str())], more].concat());
        let (auth, headers) = (browser(), upload_headers(content.len()));
        run_upload(&rig.state, auth.as_deref(), &headers, query, content.into()).await
    }

    fn assert_skipped(put: Result<Value, ApiError>) {
        let e = put.unwrap_err();
        assert_eq!((e.status.as_u16(), e.code), (409, "SKIPPED_NEW_CONFLICT"));
    }

    #[tokio::test]
    async fn an_upload_makes_its_folders() {
        let rig = Rig::new();
        let path = rig.at("new/a/b/c.txt");
        put(&rig, &path, &[("conflict", "fail")], b"c")
            .await
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"c");

        let empty = rig.at("new/empty");
        for _ in 0..2 {
            let made = put(&rig, &empty, &[("conflict", "fail"), ("dir", "1")], b"").await;
            assert_eq!(made, Ok(json!({"path": rig.normalized(&empty)})));
            assert!(empty.is_dir());
        }
    }

    #[tokio::test]
    async fn a_folder_meeting_a_file_is_kept_beside_it() {
        let rig = Rig::new();
        let shots = rig.file("d/shots", b"a file");
        let path = shots.join("a.png");
        assert_skipped(put(&rig, &path, &[("conflict", "fail")], b"png").await);

        let kept = shots.with_file_name("shots (1)");
        let told = json!({
            "path": rig.normalized(&kept.join("a.png")),
            "dirRenamed": {"from": rig.normalized(&shots), "to": rig.normalized(&kept)},
        });
        let placed = put(&rig, &path, &[("conflict", "keep")], b"png").await;
        assert_eq!(placed, Ok(told));
        assert_eq!(fs::read(&shots).unwrap(), b"a file");
        assert_eq!(fs::read(kept.join("a.png")).unwrap(), b"png");
    }

    #[tokio::test]
    async fn a_folder_replaces_the_file_it_meets() {
        let rig = Rig::new();
        let path = rig.file("d/shots", b"a file").join("a.png");
        let placed = put(&rig, &path, &[("conflict", "replace")], b"png").await;
        assert_eq!(placed, Ok(json!({"path": rig.normalized(&path)})));
        assert_eq!(fs::read(&path).unwrap(), b"png");
        let trashed: Vec<(String, String)> = rig
            .db()
            .prepare("SELECT id, reason FROM trash_items")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(trashed.len(), 1, "{trashed:?}");
        assert_eq!(trashed[0].1, "replaced");
        assert_eq!(fs::read(rig.in_trash(&trashed[0].0)).unwrap(), b"a file");
    }

    #[tokio::test]
    async fn an_empty_folder_meeting_a_file() {
        let rig = Rig::new();
        let e = rig.file("e", b"a file");
        let asked = |conflict| [("conflict", conflict), ("dir", "1")];
        assert_skipped(put(&rig, &e, &asked("fail"), b"").await);
        let kept = e.with_file_name("e (1)");
        let to = rig.normalized(&kept);
        let told = json!({"path": to, "dirRenamed": {"from": rig.normalized(&e), "to": to}});
        assert_eq!(put(&rig, &e, &asked("keep"), b"").await, Ok(told));
        assert!(kept.is_dir() && e.is_file());
        put(&rig, &e, &asked("replace"), b"").await.unwrap();
        assert!(e.is_dir());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_plan_renames_a_reserved_folder_name() {
        let rig = Rig::new();
        let protected = protected(&rig.state).await.unwrap();
        let items = [PlanItem {
            rel: "CON/x.txt".into(),
            is_dir: false,
        }];
        let plan = check_plan(&protected, &rig.folder("dest"), &items).unwrap();
        let expected = json!([{"rel": "CON/x.txt", "target": "CON_/x.txt", "renamed": true}]);
        assert_eq!(plan["items"], expected);
    }
}
