use super::*;
use crate::rig::Rig;
use crate::testing::{FakeCalls, ONE, TWO};

fn signed_in() -> Option<Extension<Auth>> {
    let id_hash = "browser".to_string();
    Some(Extension(Auth::Cookie { id_hash }))
}

fn body_of(body: &str) -> Result<Bytes, BytesRejection> {
    Ok(Bytes::copy_from_slice(body.as_bytes()))
}

#[tokio::test]
async fn nothing_without_a_sign_in() {
    let rig = Rig::new(&[&ONE, &TWO], FakeCalls::default());
    let nothing = json!({ "updating": false, "hosts": [], "pulls": [] });
    assert_eq!(rig.list(), nothing);
    let body = body_of("{\"maxAge\":0}");
    let answer = refresh(State(rig.state()), signed_in(), body).await;
    assert_eq!(answer.status(), StatusCode::ACCEPTED);
    assert_eq!(rig.list(), nothing);
    assert!(rig.calls.asked().is_empty());
}

#[test]
fn how_old_the_list_may_be() {
    assert_eq!(read_max_age(body_of("{\"maxAge\":45}")), Ok(45));
    let huge = format!("{{\"maxAge\":{}}}", u64::MAX);
    assert_eq!(read_max_age(body_of(&huge)), Ok(i64::MAX));
    for body in [
        "{}",
        "{\"maxAge\":-1}",
        "{\"maxAge\":1.5}",
        "{\"maxAge\":\"45\"}",
        "{\"maxAge\":null}",
    ] {
        let refused = read_max_age(body_of(body)).unwrap_err();
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{body}");
    }
}
