use axum::body::Bytes;
use axum::http::StatusCode;
use hub_base::body::object;
use hub_base::error::ApiError;
use serde_json::{Value, json};

use super::{KEY_LEN, Link, open, seal};

const KEY: [u8; KEY_LEN] = [7; KEY_LEN];

fn asked(body: &Value) -> Result<Link, ApiError> {
    Link::asked(&object(Ok(Bytes::from(body.to_string())))?)
}

fn answer_to(code: &str) -> Value {
    open(&KEY, code).unwrap().json("machine", "path", "diff")
}

#[test]
fn a_link_to_a_diff() {
    for from in [json!(null), json!("src/old.ts")] {
        for group in ["uncommitted", "committed"] {
            let body = json!({
                "machine": "89",
                "path": "src/login.ts",
                "diff": { "root": "D:\\work\\app", "group": group, "from": from },
            });
            let code = seal(&KEY, &asked(&body).ok().unwrap());
            assert_eq!(answer_to(&code), body);
        }
    }
}

#[test]
fn a_link_to_a_file_has_no_diff() {
    let body = json!({ "machine": "local", "path": "/w/a.ts" });
    let code = seal(&KEY, &asked(&body).ok().unwrap());
    assert_eq!(answer_to(&code), body);

    let made_before_diffs =
        "AQEBAQEBAQEBAQEBB2jsNarHTaJA6NDPXmtRx3RlyijtmlSVVoa3-I8gz7Ey0Pq7X7lnmGaXOQ";
    assert_eq!(answer_to(made_before_diffs), body);
}

#[test]
fn a_diff_that_cannot_be_read_is_a_bad_request() {
    for diff in [
        json!(null),
        json!("uncommitted"),
        json!(["/w", "uncommitted"]),
        json!({ "group": "uncommitted", "from": null }),
        json!({ "root": "/w", "from": null }),
        json!({ "root": 1, "group": "uncommitted", "from": null }),
        json!({ "root": "/w", "group": "staged", "from": null }),
        json!({ "root": "/w", "group": "uncommitted", "from": 5 }),
    ] {
        let body = json!({ "machine": "local", "path": "a.ts", "diff": diff });
        let refused = asked(&body).err().unwrap_or_else(|| panic!("{diff}"));
        assert_eq!(refused.code, "BAD_REQUEST", "{diff}");
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{diff}");
    }
}
