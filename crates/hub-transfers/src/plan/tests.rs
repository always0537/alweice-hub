use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hub_files::manage::errors::ItemError;
use hub_files::transfer::target::{Checked, CheckedItem};
use hub_machines::machines::datalink::LinkError;
use serde_json::{Value, json};

use super::*;
use crate::fake::{Fake, FakeSides};

const NOW: i64 = 1_800_000_000;

fn view(id: &str, os: &str) -> MachineView {
    MachineView {
        id: id.to_string(),
        name: id.to_string(),
        target: "wc@box".to_string(),
        os: os.to_string(),
        state: MachineState::Connected,
        reason: None,
        actions: Vec::new(),
        warnings: Vec::new(),
        compatible: true,
        remote_version: Some("1.0.0".to_string()),
        remote_api: Some(hub_base::API_VERSION),
        features: hub_machines::hub::FEATURES
            .iter()
            .map(|f| f.to_string())
            .collect(),
        held_build: None,
    }
}

/// What X holds: each top path's items under it (`""` for the top itself).
/// One item under a top: its path under it, kind and size.
type Entry = (String, TransferKind, u64);

type World = HashMap<String, Vec<Entry>>;

fn last(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

/// X's plan of `paths` in `world` as I1 gives it; a path not in it is gone.
fn plan_lines(world: &World, paths: &[PathBuf], no_trash: &[&str]) -> Vec<PlanLine> {
    let mut tops = Vec::new();
    let mut items = Vec::new();
    for (n, p) in paths.iter().enumerate() {
        let path = p.to_string_lossy().replace('\\', "/");
        let found = world.get(&path);
        tops.push(Top {
            path: path.clone(),
            name: last(&path),
            kind: found.map(|f| f[0].1),
            trash: found.map(|_| !no_trash.contains(&path.as_str())),
            error: found.is_none().then(ItemError::gone),
        });
        for (rel, kind, size) in found.into_iter().flatten() {
            items.push(PlanLine::Item(PlanItem {
                top: n,
                rel: rel.clone(),
                kind: Some(*kind),
                size: (*kind == TransferKind::File).then_some(*size),
                mtime: Some(1),
                mode: Some(None),
                target: None,
                error: None,
            }));
        }
    }
    let mut lines = vec![PlanLine::Tops(tops)];
    lines.extend(items);
    lines.push(PlanLine::End { files: 0, bytes: 0 });
    lines
}

struct Rig {
    _dir: tempfile::TempDir,
    db: Db,
    fake: Arc<Fake>,
    sides: FakeSides,
    views: Arc<Mutex<HashMap<String, (MachineView, bool)>>>,
    home: PathBuf,
    plans: Plans,
    local_windows: bool,
}

fn file(rel: &str, size: u64) -> Entry {
    (rel.to_string(), TransferKind::File, size)
}

fn dir(rel: &str) -> Entry {
    (rel.to_string(), TransferKind::Dir, 0)
}

/// X's world, a check that keeps every name and finds nothing, and machines m1 and m2 on
/// Linux.
fn rig(world: World) -> Rig {
    rig_with(world, &[])
}

fn rig_with(world: World, no_trash: &'static [&'static str]) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::new(crate::store::open(dir.path()).unwrap());
    let fake = Fake::new();
    fake.on_plan(move |paths| {
        Ok(plan_lines(&world, paths, no_trash)
            .into_iter()
            .map(Ok)
            .collect())
    });
    fake.on_check(|_, items| Ok(keep_names(items)));
    let views = HashMap::from([
        ("m1".to_string(), (view("m1", "linux"), false)),
        ("m2".to_string(), (view("m2", "linux"), false)),
    ]);
    Rig {
        home: dir.path().join("home"),
        _dir: dir,
        db,
        sides: FakeSides(fake.clone()),
        fake,
        views: Arc::new(Mutex::new(views)),
        plans: Plans::default(),
        local_windows: false,
    }
}

fn keep_names(items: &[Incoming]) -> Checked {
    Checked {
        items: items
            .iter()
            .map(|i| CheckedItem {
                rel: i.rel.clone(),
                target: i.rel.clone(),
                renamed: false,
            })
            .collect(),
        conflicts: Vec::new(),
    }
}

impl Rig {
    async fn post(&self, body: Value) -> Result<Value, ApiError> {
        let views = self.views.clone();
        let machine = move |m: &MachineId| views.lock().unwrap().get(m).cloned();
        let internal = |_: &str, _: String| ApiError::internal();
        let env = Env {
            sides: &self.sides,
            db: &self.db,
            home: Some(&self.home),
            machine: &machine,
            local_windows: self.local_windows,
            now: NOW,
            internal: &internal,
        };
        post(&env, &self.plans, body.as_object().unwrap()).await
    }

    fn ready(&self, id: &str) -> Arc<Ready> {
        self.plans.take_ready(id, NOW, |_| Ok(())).unwrap()
    }

    fn set_os(&self, m: &str, os: &str) {
        self.views.lock().unwrap().get_mut(m).unwrap().0.os = os.to_string();
    }
}

/// A plan of `paths` on m2 to `/y/in` on m1.
fn body(op: &str, paths: &[&str]) -> Value {
    json!({"op": op, "from": "m2", "paths": paths, "to": "m1", "dest": "/y/in"})
}

fn code(e: &ApiError) -> (u16, &str) {
    (e.status.as_u16(), e.code)
}

fn world(entries: &[(&str, Vec<Entry>)]) -> World {
    entries
        .iter()
        .map(|(p, items)| (p.to_string(), items.clone()))
        .collect()
}

// ---- V1: the plan's answer ----

#[tokio::test]
async fn a_plan_counts_the_files_and_bytes() {
    let r = rig(world(&[(
        "/x/data",
        vec![dir(""), file("a.txt", 3), dir("sub"), file("sub/b.bin", 5)],
    )]));
    let got = r.post(body("copy", &["/x/data"])).await.unwrap();
    let id = got["plan"].as_str().unwrap().to_string();
    assert!(ulid::Ulid::from_string(&id).is_ok());
    assert_eq!(
        got,
        json!({"plan": id, "files": 2, "bytes": 8, "conflicts": [], "renamed": []})
    );
    let checks = r.fake.checks.lock().unwrap().clone();
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].0, PathBuf::from("/y/in"));
    let rels: Vec<&str> = checks[0].1.iter().map(|i| i.rel.as_str()).collect();
    assert_eq!(rels, ["data", "data/a.txt", "data/sub", "data/sub/b.bin"]);
}

// ---- V2 ----

#[tokio::test]
async fn a_name_windows_cannot_take_is_renamed() {
    let r = rig(world(&[("/x/data", vec![dir(""), file("a:b.png", 1)])]));
    r.set_os("m1", "windows");
    r.fake.on_check(|_, items| {
        let mut checked = keep_names(items);
        for it in &mut checked.items {
            it.target = it.rel.replace(':', "_");
            it.renamed = it.target != it.rel;
        }
        Ok(checked)
    });
    let got = r.post(body("copy", &["/x/data"])).await.unwrap();
    assert_eq!(
        got["renamed"],
        json!([{"from": "data/a:b.png", "to": "data/a_b.png"}])
    );
    let ready = r.ready(got["plan"].as_str().unwrap());
    assert_eq!(ready.items[1].dest_rel, "data/a_b.png");
    assert_eq!(ready.items[1].rel, "a:b.png");
}

#[tokio::test]
async fn y_s_conflicts_are_answered() {
    let r = rig(world(&[("/x/data", vec![dir(""), file("a.txt", 1)])]));
    r.fake.on_check(|_, items| {
        let mut checked = keep_names(items);
        checked.conflicts = vec![Conflict {
            rel: "data/a.txt".into(),
            existing: Kind::File,
            incoming: Kind::File,
        }];
        Ok(checked)
    });
    let got = r.post(body("copy", &["/x/data"])).await.unwrap();
    assert_eq!(
        got["conflicts"],
        json!([{"rel": "data/a.txt", "existing": "file", "incoming": "file"}])
    );
}

// ---- V3 ----

/// A transfer in `state` to `to`, putting `items` (`dest_rel`, kind, item state) in `dest`.
async fn queued(
    db: &Db,
    id: &str,
    state: &str,
    to: &str,
    dest: &str,
    items: &[(&str, &str, &str)],
) {
    let (id, state, to, dest) = (
        id.to_string(),
        state.to_string(),
        to.to_string(),
        dest.to_string(),
    );
    let items: Vec<(String, String, String)> = items
        .iter()
        .map(|(r, k, s)| (r.to_string(), k.to_string(), s.to_string()))
        .collect();
    db.call(move |c| {
        c.execute(
            "INSERT INTO transfers (id, op, from_machine, to_machine, dest, name, count, state,
                                    files, done_files, bytes, done_bytes, failed, seq, at)
             VALUES (?1, 'copy', 'local', ?2, ?3, 'x', 1, ?4, 0, 0, 0, 0, 0, 0, 0)",
            rusqlite::params![id, to, dest, state],
        )?;
        for (n, (rel, kind, st)) in items.iter().enumerate() {
            c.execute(
                "INSERT INTO transfer_items (transfer, seq, top, rel, kind, dest_rel, answer, state)
                 VALUES (?1, ?2, '/x', '', ?3, ?4, 'fail', ?5)",
                rusqlite::params![id, n as i64, kind, rel, st],
            )?;
        }
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn what_the_transfers_ahead_put_there_is_a_conflict() {
    let r = rig(world(&[(
        "/x/data",
        vec![
            dir(""),
            file("a.txt", 1),
            dir("sub"),
            file("sub/e", 1),
            file("c.txt", 1),
            file("d.txt", 1),
            file("f", 1),
        ],
    )]));
    queued(
        &r.db,
        "T1",
        "queued",
        "m1",
        "/y/in",
        &[
            ("data", "dir", "todo"),
            ("data/a.txt", "file", "todo"),
            ("data/sub", "dir", "todo"),
            ("data/f", "dir", "todo"),
            ("data/c.txt", "file", "done"),
        ],
    )
    .await;
    queued(
        &r.db,
        "T2",
        "done",
        "m1",
        "/y/in/",
        &[("data/c.txt", "file", "todo")],
    )
    .await;
    queued(
        &r.db,
        "T3",
        "waiting",
        "m2",
        "/y/in",
        &[("data/d.txt", "file", "todo")],
    )
    .await;
    let got = r.post(body("copy", &["/x/data"])).await.unwrap();
    assert_eq!(
        got["conflicts"],
        json!([
            {"rel": "data/a.txt", "existing": "file", "incoming": "file"},
            {"rel": "data/f", "existing": "dir", "incoming": "file"},
        ])
    );
}

#[tokio::test]
async fn the_transfers_ahead_add_to_y_s_conflicts_without_repeating_them() {
    let r = rig(world(&[(
        "/x/data",
        vec![dir(""), dir("sub"), file("sub/a", 1), file("b", 1)],
    )]));
    r.fake.on_check(|_, items| {
        let mut checked = keep_names(items);
        checked.conflicts = vec![Conflict {
            rel: "data/sub".into(),
            existing: Kind::File,
            incoming: Kind::Dir,
        }];
        Ok(checked)
    });
    queued(
        &r.db,
        "T1",
        "running",
        "m1",
        "/y/in",
        &[
            ("data/sub", "file", "todo"),
            ("data/sub/a", "file", "todo"),
            ("data/b", "file", "started"),
        ],
    )
    .await;
    let got = r.post(body("copy", &["/x/data"])).await.unwrap();
    assert_eq!(
        got["conflicts"],
        json!([
            {"rel": "data/sub", "existing": "file", "incoming": "dir"},
            {"rel": "data/b", "existing": "file", "incoming": "file"},
        ])
    );
}

#[tokio::test]
async fn on_windows_another_case_is_the_same_path() {
    let r = rig(world(&[("/x/data", vec![dir(""), file("a.txt", 1)])]));
    queued(
        &r.db,
        "T1",
        "queued",
        "m1",
        "C:\\Y\\In\\",
        &[("DATA/A.TXT", "file", "todo")],
    )
    .await;
    let mut b = body("copy", &["/x/data"]);
    b["dest"] = json!("c:/y/in");
    let got = r.post(b.clone()).await.unwrap();
    assert_eq!(got["conflicts"], json!([]));
    r.set_os("m1", "windows");
    let got = r.post(b).await.unwrap();
    assert_eq!(
        got["conflicts"],
        json!([{"rel": "data/a.txt", "existing": "file", "incoming": "file"}])
    );
}

// ---- V4 ----

#[tokio::test]
async fn a_move_lists_the_tops_without_a_trash() {
    let w = world(&[
        ("/x/a", vec![file("", 1)]),
        ("/mnt/share/videos", vec![dir("")]),
    ]);
    let r = rig_with(w, &["/mnt/share/videos"]);
    let got = r
        .post(body("move", &["/x/a", "/mnt/share/videos"]))
        .await
        .unwrap();
    assert_eq!(got["noTrash"], json!(["/mnt/share/videos"]));
    let got = r
        .post(body("copy", &["/x/a", "/mnt/share/videos"]))
        .await
        .unwrap();
    assert!(got.get("noTrash").is_none(), "{got}");
    let got = r.post(body("move", &["/x/a"])).await.unwrap();
    assert_eq!(got["noTrash"], json!([]));
}

// ---- V5 ----

#[tokio::test]
async fn the_paths_come_in_batches() {
    let r = rig(world(&[
        ("/x/a", vec![file("", 1)]),
        ("/x/b", vec![file("", 2)]),
    ]));
    let mut first = body("copy", &["/x/a"]);
    first["final"] = json!(false);
    let got = r.post(first).await.unwrap();
    let id = got["plan"].as_str().unwrap().to_string();
    assert_eq!(got, json!({"plan": id}));
    assert!(
        r.fake.plans.lock().unwrap().is_empty(),
        "walked before the last batch"
    );
    // A later batch is read for its plan, paths and final only.
    let got = r
        .post(json!({"plan": id, "paths": ["/x/b"], "op": "nonsense", "to": "zz"}))
        .await
        .unwrap();
    assert_eq!(got["files"], 2);
    assert_eq!(got["bytes"], 3);
    assert_eq!(got["plan"], json!(id));
    // Its paths are gone once it is made.
    let again = r
        .post(json!({"plan": id, "paths": ["/x/b"]}))
        .await
        .unwrap_err();
    assert_eq!(code(&again), (404, "PLAN_GONE"));
    let unknown = r
        .post(json!({"plan": "nope", "paths": []}))
        .await
        .unwrap_err();
    assert_eq!(code(&unknown), (404, "PLAN_GONE"));
}

#[tokio::test]
async fn a_plan_not_finished_in_ten_minutes_is_gone() {
    let r = rig(world(&[("/x/a", vec![file("", 1)])]));
    let mut first = body("copy", &["/x/a"]);
    first["final"] = json!(false);
    let id = r.post(first).await.unwrap()["plan"]
        .as_str()
        .unwrap()
        .to_string();
    let views = r.views.clone();
    let machine = move |m: &MachineId| views.lock().unwrap().get(m).cloned();
    let internal = |_: &str, _: String| ApiError::internal();
    let env = Env {
        sides: &r.sides,
        db: &r.db,
        home: Some(&r.home),
        machine: &machine,
        local_windows: false,
        now: NOW + PLAN_KEPT,
        internal: &internal,
    };
    let late = json!({"plan": id, "paths": []});
    let e = post(&env, &r.plans, late.as_object().unwrap())
        .await
        .unwrap_err();
    assert_eq!(code(&e), (404, "PLAN_GONE"));
}

#[tokio::test]
async fn at_most_a_thousand_paths_in_all() {
    let r = rig(World::new());
    let many: Vec<String> = (0..600).map(|n| format!("/x/{n}")).collect();
    let mut first = json!({"op": "copy", "from": "m2", "paths": many, "to": "m1",
                           "dest": "/y/in", "final": false});
    let id = r.post(first.take()).await.unwrap()["plan"]
        .as_str()
        .unwrap()
        .to_string();
    let more: Vec<String> = (600..1001).map(|n| format!("/x/{n}")).collect();
    let e = r
        .post(json!({"plan": id, "paths": more}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), (400, "BAD_REQUEST"));
}

#[tokio::test]
async fn long_paths_are_planned_in_two_requests_with_their_tops_numbered_on() {
    let paths: Vec<String> = (0..1000)
        .map(|n| format!("/x/{}{n:04}", "p".repeat(60)))
        .collect();
    let w: World = paths
        .iter()
        .map(|p| (p.clone(), vec![file("", 1)]))
        .collect();
    let r = rig(w);
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    let got = r.post(body("copy", &refs)).await.unwrap();
    assert_eq!(got["files"], 1000);
    let plans = r.fake.plans.lock().unwrap().clone();
    assert_eq!(plans.len(), 2);
    for batch in &plans {
        let sent: Vec<String> = batch
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        assert!(json!({"paths": sent}).to_string().len() <= 48 * 1024);
    }
    assert_eq!(plans.concat().len(), 1000);
    let ready = r.ready(got["plan"].as_str().unwrap());
    for (n, it) in ready.items.iter().enumerate() {
        assert_eq!(it.top, n);
        assert_eq!(ready.tops[it.top].path, paths[n]);
        assert_eq!(it.dest_rel, last(&paths[n]));
    }
}

#[tokio::test]
async fn many_items_are_checked_in_batches_each_once_in_order() {
    let mut items = vec![dir("")];
    items.extend((1..12_000).map(|n| file(&format!("f{n:05}"), 1)));
    let r = rig(world(&[("/x/big", items)]));
    let mut calls = 0;
    r.fake.on_check(move |_, items| {
        calls += 1;
        let mut checked = keep_names(items);
        // Each check reports the folder above its items again; the second also one under it.
        checked.conflicts.push(Conflict {
            rel: "big".into(),
            existing: Kind::File,
            incoming: Kind::Dir,
        });
        if calls == 2 {
            checked.conflicts.push(Conflict {
                rel: "big/f00001".into(),
                existing: Kind::File,
                incoming: Kind::File,
            });
        }
        Ok(checked)
    });
    let got = r.post(body("copy", &["/x/big"])).await.unwrap();
    assert_eq!(
        got["conflicts"],
        json!([{"rel": "big", "existing": "file", "incoming": "dir"}])
    );
    let checks = r.fake.checks.lock().unwrap().clone();
    assert!(checks.len() > 3, "{}", checks.len());
    let mut all = Vec::new();
    for (dest, items) in &checks {
        assert!(items.len() <= 5000);
        let sent: Vec<Value> = items
            .iter()
            .map(|i| json!({"rel": i.rel, "kind": kind_name(i.kind)}))
            .collect();
        let body = json!({"dest": dest.to_string_lossy(), "items": sent}).to_string();
        assert!(body.len() <= 48 * 1024, "{}", body.len());
        all.extend(items.iter().map(|i| i.rel.clone()));
    }
    let mut want = vec!["big".to_string()];
    want.extend((1..12_000).map(|n| format!("big/f{n:05}")));
    assert_eq!(all, want);
}

#[test]
fn a_conflict_under_one_found_before_is_dropped() {
    let c = |rel: &str| Conflict {
        rel: rel.into(),
        existing: Kind::File,
        incoming: Kind::File,
    };
    let mut all = vec![c("a/b")];
    merge(&mut all, vec![c("a/b"), c("a/b/c"), c("a/bc"), c("a")]);
    let rels: Vec<&str> = all.iter().map(|c| c.rel.as_str()).collect();
    assert_eq!(rels, ["a/b", "a/bc", "a"]);
}

// ---- V6 ----

#[test]
fn a_machine_that_cannot_take_a_transfer_is_refused() {
    let ok = view("m1", "linux");
    assert!(machine_check("m1", &ok, false).is_ok());
    let e = machine_check("m1", &ok, true).unwrap_err();
    assert_eq!(code(&e), (409, "MACHINE_UNAVAILABLE"));
    assert!(e.message.contains("m1"), "{}", e.message);
    let offline = MachineView {
        state: MachineState::Offline,
        ..ok.clone()
    };
    assert_eq!(
        code(&machine_check("m1", &offline, false).unwrap_err()),
        (409, "MACHINE_UNAVAILABLE")
    );
    let incompatible = MachineView {
        compatible: false,
        ..ok.clone()
    };
    assert_eq!(
        code(&machine_check("m1", &incompatible, false).unwrap_err()),
        (409, "MACHINE_INCOMPATIBLE")
    );
    let old = MachineView {
        features: vec!["files".into(), "files-manage".into()],
        ..ok
    };
    let e = machine_check("m1", &old, false).unwrap_err();
    assert_eq!(code(&e), (409, "MACHINE_OUTDATED"));
    assert!(e.message.contains("m1"), "{}", e.message);
}

#[tokio::test]
async fn the_first_batch_is_checked_in_order() {
    let r = rig(world(&[("/x/a", vec![file("", 1)])]));
    let cases = [
        (
            json!({"op": 1, "from": "zz", "paths": ["/x/a"], "to": "m1", "dest": "/y"}),
            (400, "BAD_REQUEST"),
        ),
        (
            json!({"op": "zip", "from": "zz", "paths": ["/x/a"], "to": "zz", "dest": "/y"}),
            (400, "BAD_REQUEST"),
        ),
        (
            json!({"op": "copy", "from": "zz", "paths": ["/x/a"], "to": "zz", "dest": "/y"}),
            (404, "MACHINE_NOT_FOUND"),
        ),
        (
            json!({"op": "copy", "from": "m1", "paths": ["/x/a"], "to": "m1", "dest": "/y"}),
            (400, "BAD_REQUEST"),
        ),
        (
            json!({"op": "copy", "from": "local", "paths": "/x/a", "to": "m1", "dest": "/y"}),
            (400, "BAD_REQUEST"),
        ),
    ];
    for (b, want) in cases {
        let e = r.post(b.clone()).await.unwrap_err();
        assert_eq!(code(&e), want, "{b}");
    }
    // A machine that cannot be used is found once the plan is made, not before.
    r.views.lock().unwrap().get_mut("m1").unwrap().1 = true;
    let mut first = body("copy", &["/x/a"]);
    first["final"] = json!(false);
    let id = r.post(first).await.unwrap()["plan"]
        .as_str()
        .unwrap()
        .to_string();
    let e = r.post(json!({"plan": id, "paths": []})).await.unwrap_err();
    assert_eq!(code(&e), (409, "MACHINE_UNAVAILABLE"));
}

// ---- V20 ----

#[tokio::test]
async fn a_top_that_cannot_be_read_is_a_failed_item_of_its_own() {
    let r = rig(world(&[("/x/data", vec![dir(""), file("a.txt", 4)])]));
    let got = r.post(body("copy", &["/x/gone", "/x/data"])).await.unwrap();
    assert_eq!(got["files"], 1);
    assert_eq!(got["bytes"], 4);
    let ready = r.ready(got["plan"].as_str().unwrap());
    let gone = &ready.items[0];
    assert_eq!(gone.top, 0);
    assert_eq!(gone.rel, "");
    assert_eq!(gone.kind, None);
    assert_eq!(gone.dest_rel, "gone");
    assert_eq!(gone.error.as_ref().unwrap()["code"], "ITEM_GONE");
    assert_eq!(ready.items[1].dest_rel, "data");
    // Y is asked about what X could read only.
    let checks = r.fake.checks.lock().unwrap().clone();
    let rels: Vec<&str> = checks[0].1.iter().map(|i| i.rel.as_str()).collect();
    assert_eq!(rels, ["data", "data/a.txt"]);
}

#[tokio::test]
async fn this_machine_s_paths_are_normalized() {
    let mut r = rig(World::new());
    r.local_windows = hub_platform::host_os() == hub_platform::HostOs::Windows;
    let home = r.home.clone();
    let data = home.join("data");
    let key = data.to_string_lossy().replace('\\', "/");
    let w = world(&[(&key, vec![file("", 1)])]);
    r.fake
        .on_plan(move |paths| Ok(plan_lines(&w, paths, &[]).into_iter().map(Ok).collect()));
    let rel = json!({"op": "copy", "from": "local", "paths": ["data"], "to": "m1", "dest": "/y"});
    assert_eq!(code(&r.post(rel).await.unwrap_err()), (400, "BAD_REQUEST"));
    let got = r
        .post(
            json!({"op": "copy", "from": "local", "paths": ["~/data"], "to": "m1",
                     "dest": "/y"}),
        )
        .await
        .unwrap();
    assert_eq!(got["files"], 1);
    assert_eq!(r.fake.plans.lock().unwrap().last().unwrap(), &vec![data]);
    let to_here = json!({"op": "copy", "from": "m1", "paths": ["/x"], "to": "local",
                         "dest": "in"});
    assert_eq!(
        code(&r.post(to_here).await.unwrap_err()),
        (400, "BAD_REQUEST")
    );
    let got = r
        .post(
            json!({"op": "copy", "from": "m1", "paths": [key], "to": "local",
                     "dest": "~/in"}),
        )
        .await
        .unwrap();
    let ready = r.ready(got["plan"].as_str().unwrap());
    assert_eq!(Path::new(&ready.dest), home.join("in"));
    let checks = r.fake.checks.lock().unwrap().clone();
    assert_eq!(checks.last().unwrap().0, home.join("in"));
}

#[tokio::test]
async fn x_s_plan_failing_is_answered() {
    let r = rig(World::new());
    r.fake
        .on_plan(|_| Err(SideError::item("BAD_REQUEST", "Not an absolute path: x")));
    let e = r.post(body("copy", &["x"])).await.unwrap_err();
    assert_eq!(code(&e), (400, "BAD_REQUEST"));
    assert_eq!(e.message, "Not an absolute path: x");
    r.fake
        .on_plan(|_| Err(SideError::item("NEW_CODE", "Not known here.")));
    let e = r.post(body("copy", &["/x"])).await.unwrap_err();
    assert_eq!(code(&e), (424, "FAILED"));
    assert_eq!(e.message, "Not known here.");
    for broke in [
        SideError::Machine(LinkError::MachineOffline),
        SideError::Interrupted("cut".into()),
    ] {
        r.fake.on_plan(move |_| Err(broke.clone()));
        let e = r.post(body("copy", &["/x"])).await.unwrap_err();
        assert_eq!(code(&e), (409, "MACHINE_UNAVAILABLE"));
        assert!(e.message.contains("m2"), "{}", e.message);
    }
    // A plan that stops before its end, or breaks off in the middle.
    r.fake.on_plan(|_| Ok(vec![Ok(PlanLine::Tops(Vec::new()))]));
    let e = r.post(body("copy", &["/x"])).await.unwrap_err();
    assert_eq!(code(&e), (409, "MACHINE_UNAVAILABLE"));
    r.fake.on_plan(|_| {
        Ok(vec![
            Ok(PlanLine::Tops(Vec::new())),
            Err(SideError::Interrupted("cut".into())),
        ])
    });
    let e = r.post(body("copy", &["/x"])).await.unwrap_err();
    assert_eq!(code(&e), (409, "MACHINE_UNAVAILABLE"));
    // Y's side not there.
    let r = rig(world(&[("/x/a", vec![file("", 1)])]));
    r.fake.hook(|call| {
        (call == "side m1").then_some(crate::fake::Act::Fail(SideError::Machine(
            LinkError::MachineOffline,
        )))
    });
    let e = r.post(body("copy", &["/x/a"])).await.unwrap_err();
    assert_eq!(code(&e), (409, "MACHINE_UNAVAILABLE"));
    assert!(e.message.contains("m1"), "{}", e.message);
}
