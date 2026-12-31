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

#[test]
fn what_a_merge_has_to_say() {
    let whole = json!({
        "key": "one:acme/web-app:1", "head": "5842fd26aaaa", "updatedAt": 10,
        "method": "rebase", "deleteBranch": true,
    });
    let seen = |head: Option<&str>| Seen {
        head: head.map(str::to_string),
        updated_at: 10,
    };
    let how = MergeHow {
        method: Method::Rebase,
        delete_branch: true,
    };
    let key = "one:acme/web-app:1".to_string();
    let read = |body: &Value| read_merge(body_of(&body.to_string()));
    let expected = (key.clone(), seen(Some("5842fd26aaaa")), how);
    assert_eq!(read(&whole), Ok(expected));
    let mut no_head = whole.clone();
    no_head["head"] = Value::Null;
    assert_eq!(read(&no_head), Ok((key, seen(None), how)));

    for (field, bad) in [
        ("key", json!(1)),
        ("head", json!(5)),
        ("updatedAt", json!("10")),
        ("method", json!("fast-forward")),
        ("deleteBranch", Value::Null),
    ] {
        let mut without = whole.clone();
        without.as_object_mut().unwrap().remove(field);
        let mut wrong = whole.clone();
        wrong[field] = bad;
        for body in [without, wrong] {
            let refused = read(&body).unwrap_err();
            assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{body}");
        }
    }
}
