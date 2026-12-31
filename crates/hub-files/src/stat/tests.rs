use super::*;

#[test]
fn a_bad_body_is_refused() {
    let many: Vec<String> = (0..201).map(|i| format!("/p{i}")).collect();
    let long: Vec<String> = (0..200)
        .map(|i| format!("/{i}{}", "x".repeat(300)))
        .collect();
    let long = json!({ "paths": long }).to_string();
    assert!(long.len() > 48 * 1024 && long.len() < 64 * 1024);
    for (what, body) in [
        ("201 paths", json!({ "paths": many }).to_string()),
        ("not a list", json!({ "paths": "/x" }).to_string()),
        ("not strings", json!({ "paths": ["/x", 1] }).to_string()),
        ("no paths", json!({}).to_string()),
        ("not an object", json!(["/x"]).to_string()),
        ("not JSON", "paths".to_string()),
        ("over 48 KiB", long),
    ] {
        let e = read_body(Ok(body.into())).unwrap_err();
        assert_eq!((e.status.as_u16(), e.code), (400, "BAD_REQUEST"), "{what}");
    }
}

#[tokio::test]
async fn no_paths_have_no_items() {
    use crate::rig::{Answer, Rig, body, browser};
    let rig = Rig::new();
    let none = body(&json!({ "paths": [] }));
    let answer = stat(rig.state(), browser(), HeaderMap::new(), none).await;
    assert_eq!(Answer::of(answer).await.json(), json!({ "items": [] }));
}
