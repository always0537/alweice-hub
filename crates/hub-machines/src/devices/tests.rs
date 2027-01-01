use std::sync::Arc;

use hub_base::testing::{START, while_writing};

use super::*;
use crate::machines::tests::{Harness, harness};
use crate::state::tests::{answer_of, answer_of as read, browser, refused, state_with};
use crate::testing::FakeUpdater;

const THIS: &str = "this-browser";
const DEVICE: &str = "0123456789abcdef0123456789abcdef";

#[tokio::test]
async fn devices_are_listed_renamed_and_removed_while_another_connection_writes() {
    let h = harness(Vec::new());
    let state = state_with(&h, Arc::new(FakeUpdater::default())).await;
    let row = params![THIS, START + 1000, START, DEVICE];
    let sql = "INSERT INTO login_sessions (id_hash, expires_at, extended_at, device_id, name)
               VALUES (?1, ?2, ?3, ?4, 'Chrome on Windows')";
    h.db.call_blocking(|c| c.execute(sql, row)).unwrap();
    let id_hash = THIS.to_string();
    let browser = || {
        Some(Extension(Auth::Cookie {
            id_hash: id_hash.clone(),
        }))
    };
    let device = || Path(DEVICE.to_string());
    let dir = h.dir.path();

    let listed = while_writing(dir, list(State(state.clone()), browser())).await;
    let (status, body) = read(listed).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["devices"][0]["id"], DEVICE);

    let name = Ok(Bytes::from(r#"{"name": "Desk"}"#));
    let renamed = rename(State(state.clone()), browser(), device(), name);
    let (status, body) = read(while_writing(dir, renamed).await).await;
    assert_eq!((status, &body["name"]), (200, &json!("Desk")), "{body}");

    let removed = remove(State(state.clone()), browser(), device());
    let (status, body) = read(while_writing(dir, removed).await).await;
    assert_eq!(status, 204, "{body}");
    let (_, body) = read(list(State(state), browser()).await).await;
    assert_eq!(body["devices"], json!([]));
}

const LOCK_AFTER: i64 = 300;

struct Fixture {
    state: MachinesState,
    _h: Harness,
}

impl Fixture {
    async fn new() -> Fixture {
        let h = harness(Vec::new());
        let state = state_with(&h, Arc::default()).await;
        assert_eq!(state.auth.lock_after_secs(), LOCK_AFTER);
        Fixture { state, _h: h }
    }

    async fn sql(&self, sql: &'static str) {
        let done = self.state.db.call(move |c| c.execute_batch(sql)).await;
        done.unwrap();
    }

    async fn sign_in(&self, id_hash: &str, last_used_at: Option<i64>) {
        let id = id_hash.to_string();
        let insert = "INSERT INTO login_sessions
                          (id_hash, expires_at, extended_at, device_id, name, last_used_at)
                      VALUES (?1, ?2, ?3, 'device-' || ?1, 'Chrome on Windows', ?4)";
        let done = self.state.db.call(move |c| {
            let row = params![id, START + 86_400, START, last_used_at];
            c.execute(insert, row)
        });
        done.await.unwrap();
        self.state.auth.locks.unlock(id_hash, START);
    }

    async fn listed_for(&self, id_hash: &str) -> Vec<Value> {
        let id_hash = id_hash.to_string();
        let auth = Some(Extension(Auth::Cookie { id_hash }));
        let (status, body) = answer_of(list(State(self.state.clone()), auth).await).await;
        assert_eq!(status, 200, "{body}");
        body["devices"].as_array().unwrap().clone()
    }

    async fn rename(&self, body: &str) -> (u16, Value) {
        let (state, id) = (State(self.state.clone()), Path("device-a".to_string()));
        let body = Ok(Bytes::from(body.to_string()));
        answer_of(rename(state, browser(), id, body).await).await
    }

    async fn stored_name(&self) -> String {
        let name = "SELECT name FROM login_sessions WHERE id_hash = 'a'";
        let name = move |c: &mut Connection| c.query_row(name, [], |r| r.get(0));
        self.state.db.call(name).await.unwrap()
    }
}

fn each(devices: &[Value], key: &str) -> Vec<Value> {
    devices.iter().map(|device| device[key].clone()).collect()
}

#[tokio::test]
async fn lists_this_device() {
    let f = Fixture::new().await;
    f.sign_in("a", Some(START - 5)).await;
    let device = json!({
        "id": "device-a",
        "name": "Chrome on Windows",
        "thisDevice": true,
        "state": "in_use",
        "lastUsedAt": START - 5,
        "passkey": false,
        "notifications": false,
    });
    assert_eq!(f.listed_for("a").await, [device]);
}

#[tokio::test]
async fn sorts_this_device_first_then_by_last_use() {
    let f = Fixture::new().await;
    for (id_hash, last_used_at) in [
        ("never", None),
        ("a", Some(START - 20)),
        ("b", Some(START - 10)),
        ("c", Some(START)),
    ] {
        f.sign_in(id_hash, last_used_at).await;
    }
    let listed = f.listed_for("a").await;
    let ids = ["device-a", "device-c", "device-b", "device-never"];
    assert_eq!(each(&listed, "id"), ids);
    let last_used = json!([START - 20, START, START - 10, null]);
    assert_eq!(json!(each(&listed, "lastUsedAt")), last_used);

    let listed = f.listed_for("b").await;
    let ids = ["device-b", "device-c", "device-a", "device-never"];
    assert_eq!(each(&listed, "id"), ids);
    assert_eq!(each(&listed, "thisDevice"), [true, false, false, false]);
}

#[tokio::test]
async fn shows_in_use_and_locked() {
    let f = Fixture::new().await;
    for id_hash in ["a", "b", "idle", "locked"] {
        f.sign_in(id_hash, Some(START)).await;
    }
    let locks = &f.state.auth.locks;
    for id_hash in ["a", "b"] {
        locks.touch(id_hash, START - LOCK_AFTER + 1);
    }
    locks.touch("idle", START - LOCK_AFTER);
    locks.lock("locked");
    let listed = f.listed_for("a").await;
    let mut states: Vec<_> = listed
        .iter()
        .map(|d| (d["id"].as_str().unwrap(), d["state"].as_str().unwrap()))
        .collect();
    states.sort();
    let expected = [
        ("device-a", "in_use"),
        ("device-b", "in_use"),
        ("device-idle", "locked"),
        ("device-locked", "locked"),
    ];
    assert_eq!(states, expected);
}

#[tokio::test]
async fn expired_sign_ins_are_not_listed() {
    let f = Fixture::new().await;
    f.sign_in("a", None).await;
    f.sign_in("b", None).await;
    let now = f.state.clock.now();
    let expire = "UPDATE login_sessions SET expires_at = ?1 WHERE id_hash = 'b'";
    let expired = f.state.db.call(move |c| c.execute(expire, [now]));
    assert_eq!(expired.await, Ok(1));
    assert_eq!(each(&f.listed_for("a").await, "id"), ["device-a"]);
    let count = "SELECT count(*) FROM login_sessions WHERE id_hash = 'b'";
    let left = move |c: &mut Connection| c.query_row(count, [], |r| r.get::<_, i64>(0));
    assert_eq!(f.state.db.call(left).await, Ok(0));
}

#[tokio::test]
async fn shows_whether_a_passkey_is_set() {
    let f = Fixture::new().await;
    f.sign_in("a", None).await;
    f.sign_in("b", None).await;
    f.sql("UPDATE login_sessions SET passkey_id = X'0102' WHERE id_hash = 'b'")
        .await;
    let listed = f.listed_for("a").await;
    assert_eq!(each(&listed, "id"), ["device-a", "device-b"]);
    assert_eq!(each(&listed, "passkey"), [false, true]);
}

#[tokio::test]
async fn rename_checks_the_length() {
    let f = Fixture::new().await;
    f.sign_in("a", None).await;
    let too_long = "a".repeat(61);
    let refusal = refused(
        400,
        "BAD_REQUEST",
        "A device name must be 1 to 60 characters.",
    );
    for name in ["", "   ", too_long.as_str()] {
        let answer = f.rename(&json!({ "name": name }).to_string()).await;
        assert_eq!(answer, refusal, "{name:?}");
    }
    assert_eq!(f.stored_name().await, "Chrome on Windows");
    let sixty = format!("{}{}", "筆".repeat(30), "b".repeat(30));
    let body = json!({ "name": format!(" {sixty} ") }).to_string();
    let (status, device) = f.rename(&body).await;
    assert_eq!((status, &device["name"]), (200, &json!(sixty)));
    assert_eq!(f.stored_name().await, sixty);
}

#[test]
fn rename_body_checks() {
    let refusal = |body: &str| {
        let refused = new_name(Ok(Bytes::from(body.to_string()))).unwrap_err();
        (refused.status.as_u16(), refused.code, refused.message)
    };
    let bad = |message: &str| (400, "BAD_REQUEST", message.to_string());
    for body in ["[]", "\"My laptop\"", "not json"] {
        assert_eq!(refusal(body), bad("The body must be a JSON object."));
    }
    for body in ["{}", r#"{"name":null}"#, r#"{"name":5}"#] {
        assert_eq!(refusal(body), bad("\"name\" must be a string."));
    }
}
