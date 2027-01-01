#![cfg(feature = "testing")]

mod common;

use common::{PASSWORD, TestCore, browser, sign_in};
use hub_base::clock::Clock;
use serde_json::json;

fn store(core: &TestCore, id: &str, html: &str) {
    core.db()
        .execute(
            "INSERT INTO pictures (id, session, title, path, html, created_at)
             VALUES (?1, 'S1', NULL, 'p.html', ?2, ?3)",
            rusqlite::params![id, html.as_bytes(), core.clock.now() * 1000],
        )
        .unwrap();
}

#[test]
fn a_pass_shows_one_picture_while_locked_and_nothing_else() {
    let core = common::start();
    core.set_password(PASSWORD);
    let (id, other) = ("a".repeat(32), "b".repeat(32));
    store(&core, &id, "<p>The chosen picture</p>");
    store(&core, &other, "<p>The other picture</p>");
    let cookie = sign_in(&core);
    let path = format!("/api/pictures/{id}/view");
    let body = json!({ "path": path }).to_string();
    let r = browser(&core, &cookie, "POST", "/api/view-pass", Some(&body));
    assert_eq!(r.status, 200, "{}", r.body);
    let pass = r.json()["pass"].as_str().unwrap().to_string();
    let open = |path: &str| core.get(&format!("{path}?pass={pass}"));

    let r = browser(&core, &cookie, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    let r = open(&path);
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("The chosen picture"), "{}", r.body);

    let r = open(&format!("/api/pictures/{other}/view"));
    assert_eq!(r.status, 403, "{}", r.body);
    assert!(r.body.contains("This link has expired."), "{}", r.body);
    for closed in [format!("/api/pictures/{id}"), "/api/sessions".to_string()] {
        assert_eq!(open(&closed).status, 401, "{closed}");
    }

    let r = browser(&core, &cookie, "POST", "/api/auth/logout", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    let r = open(&path);
    assert_eq!(r.status, 403, "{}", r.body);
    assert!(r.body.contains("This link has expired."), "{}", r.body);
}
