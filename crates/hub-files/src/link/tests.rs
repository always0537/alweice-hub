use super::*;
use crate::rig::{Answer, Rig, body, browser};

const KEY: [u8; KEY_LEN] = [7; KEY_LEN];

fn asked(body: &Value) -> Result<Link, ApiError> {
    Link::asked(&object(Ok(Bytes::from(body.to_string())))?)
}

fn answer_to(code: &str) -> Value {
    open(&KEY, code).unwrap().json("machine", "path", "diff")
}

fn link_to(machine: &str, path: &str) -> Link {
    Link {
        machine: machine.to_string(),
        path: path.to_string(),
        diff: None,
    }
}

#[test]
fn a_link_holds_its_machine_and_path() {
    let link = link_to("89", "/home/wc/plan.md");
    let code = seal(&KEY, &link);
    let in_an_address = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    assert!(code.bytes().all(in_an_address), "{code}");
    assert_ne!(seal(&KEY, &link), code);
    let held = json!({ "machine": "89", "path": "/home/wc/plan.md" });
    assert_eq!(answer_to(&code), held);
}

#[tokio::test]
async fn a_changed_or_foreign_link_is_gone() {
    let rig = Rig::new();
    let key = key_of(&rig.state).await.unwrap();
    let code = seal(&key, &link_to("local", "C:\\w\\a.ts"));
    let resolved = async |code: &str| {
        let resolving = resolve(rig.state(), browser(), body(&json!({ "code": code })));
        Answer::of(resolving.await).await
    };
    let held = json!({ "machine": "local", "path": "C:\\w\\a.ts" });
    assert_eq!(resolved(&code).await.json(), held);

    let mid = code.len() / 2;
    let other = if &code[mid..=mid] == "A" { "B" } else { "A" };
    let changed = format!("{}{other}{}", &code[..mid], &code[mid + 1..]);
    let foreign = seal(&KEY, &link_to("local", "C:\\w\\a.ts"));
    for bad in [&*changed, &*foreign, "not base64!", "abc", ""] {
        let message = resolved(bad).await.assert_error(404, "LINK_GONE");
        assert_eq!(message, "This link no longer works.", "{bad}");
    }
}

#[tokio::test]
async fn the_key_is_32_private_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let key = LinkKey::default().get(dir.path()).await.unwrap();
    let file = dir.path().join("url-key");
    assert_eq!(std::fs::read(&file).unwrap(), key);
    assert_eq!(key.len(), 32);
    let mode = hub_platform::unix_mode(&std::fs::metadata(&file).unwrap());
    if let Some(mode) = mode {
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[tokio::test]
async fn the_key_is_made_with_the_first_link() {
    let rig = Rig::new();
    let file = rig.data_dir().join("url-key");
    assert!(!file.exists());
    let asked = body(&json!({ "machine": "local", "path": "/x" }));
    let made = Answer::of(create(rig.state(), browser(), asked).await).await;
    assert!(made.json()["code"].is_string());
    assert!(file.exists());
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
