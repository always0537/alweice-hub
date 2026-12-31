use std::sync::Arc;

use hub_base::testing::{START, while_writing};

use super::*;
use crate::machines::tests::harness;
use crate::state::tests::state_with;
use crate::testing::FakeUpdater;

const THIS: &str = "this-browser";
const DEVICE: &str = "0123456789abcdef0123456789abcdef";

async fn read(response: Response) -> (u16, Value) {
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX);
    let bytes = bytes.await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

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
