use super::*;
use crate::rig::{Answer, Rig, body, browser};

const KEY: [u8; KEY_LEN] = [7; KEY_LEN];

#[test]
fn a_link_holds_its_machine_and_path() {
    let code = seal(&KEY, "89", "/home/wc/plan.md");
    let in_an_address = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    assert!(code.bytes().all(in_an_address), "{code}");
    assert_ne!(seal(&KEY, "89", "/home/wc/plan.md"), code);
    let held = ("89".to_string(), "/home/wc/plan.md".to_string());
    assert_eq!(open(&KEY, &code), Some(held));
}

#[tokio::test]
async fn a_changed_or_foreign_link_is_gone() {
    let rig = Rig::new();
    let key = key_of(&rig.state).await.unwrap();
    let code = seal(&key, "local", "C:\\w\\a.ts");
    let resolved = async |code: &str| {
        let resolving = resolve(rig.state(), browser(), body(&json!({ "code": code })));
        Answer::of(resolving.await).await
    };
    let held = json!({ "machine": "local", "path": "C:\\w\\a.ts" });
    assert_eq!(resolved(&code).await.json(), held);

    let mid = code.len() / 2;
    let other = if &code[mid..=mid] == "A" { "B" } else { "A" };
    let changed = format!("{}{other}{}", &code[..mid], &code[mid + 1..]);
    let foreign = seal(&KEY, "local", "C:\\w\\a.ts");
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
