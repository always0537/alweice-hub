#![cfg(feature = "testing")]

mod common;

use common::{Resp, TestCore};
use hub_base::clock::Clock;

fn store(core: &TestCore, html: &str) -> String {
    let id = next_id(core);
    core.db()
        .execute(
            "INSERT INTO pictures (id, session, title, path, html, created_at)
             VALUES (?1, 'S1', NULL, 'p.html', ?2, ?3)",
            rusqlite::params![id, html.as_bytes(), core.clock.now() * 1000],
        )
        .unwrap();
    id
}

fn next_id(core: &TestCore) -> String {
    let n: i64 = core
        .db()
        .query_row("SELECT COUNT(*) FROM pictures", [], |r| r.get(0))
        .unwrap();
    format!(
        "{:032x}",
        0xabc0_0000_0000_0000_0000_0000_0000_0000 + n as u128
    )
}

const TOKEN: &str = "Abc123Abc123Abc123";

fn picture_csp(host: &str) -> String {
    format!(
        "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline' \
         http://{host}/picture-lib/ https://{host}/picture-lib/; style-src 'unsafe-inline'; \
         img-src data: blob:; font-src data:; media-src data: blob:; connect-src 'none'; \
         frame-src 'none'; worker-src 'none'; form-action 'none'; base-uri 'none'; \
         frame-ancestors http://{host} https://{host}"
    )
}

fn get(core: &TestCore, path: &str) -> Resp {
    let bearer = core.bearer();
    core.req("GET", path, &[("Authorization", &bearer)], None)
}

fn split_page(body: &str) -> (&str, &str) {
    let rest = body
        .strip_prefix("<!DOCTYPE html><script>")
        .unwrap_or_else(|| panic!("{body}"));
    rest.split_once("</script>").unwrap()
}

fn ready_token(script: &str) -> &str {
    let rest = script.split_once("var T = \"").unwrap().1;
    rest.split_once('"').unwrap().0
}

fn assert_page_headers(r: &Resp, host: &str) {
    assert_eq!(
        r.header("content-type"),
        Some("text/html; charset=utf-8"),
        "{}",
        r.body
    );
    assert_eq!(r.all("content-security-policy"), vec![picture_csp(host)]);
    assert_eq!(r.header("cache-control"), Some("no-store"));
    assert_eq!(r.header("x-content-type-options"), Some("nosniff"));
    assert_eq!(r.header("referrer-policy"), Some("no-referrer"));
}

const VIEWPORT: &str = r#"<meta name="viewport" content="width=device-width, initial-scale=1">"#;

#[test]
fn picture_page_is_sandboxed() {
    let core = common::start();
    let html = "<html><head><title>x</title></head><body><p>Hi</p></body></html>";
    let id = store(&core, html);
    let r = get(&core, &format!("/api/pictures/{id}/view?t={TOKEN}"));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_page_headers(&r, &format!("127.0.0.1:{}", core.port));
    let (script, rest) = split_page(&r.body);
    assert_eq!(ready_token(script), TOKEN);
    assert!(script.contains("alweice-picture"));
    assert!(script.contains(r#""alweice-picture-ping""#));
    assert_eq!(rest, format!("{VIEWPORT}{html}"));
}
