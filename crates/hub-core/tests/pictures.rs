//! Pictures (PRD-24): `render_html` through `/mcp`.

#![cfg(feature = "test-hooks")]

mod common;

use std::path::{Path, PathBuf};

use common::{JSON, Resp, TestCore};
use hub_core::clock::Clock;
use serde_json::{Value, json};

fn mcp(core: &TestCore, key: &str, body: &Value) -> Resp {
    let auth = format!("Bearer {key}");
    let r = core.req(
        "POST",
        "/mcp",
        &[("Authorization", &auth), JSON],
        Some(&body.to_string()),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    r
}

fn call(core: &TestCore, key: &str, args: Value) -> Value {
    let body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "render_html", "arguments": args},
    });
    mcp(core, key, &body).json()["result"].clone()
}

/// A working folder for the conversations.
fn work(core: &TestCore) -> PathBuf {
    let work = core.dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    work
}

fn drafts(core: &TestCore, session: &str) -> PathBuf {
    core.data_dir().join("drafts").join(session)
}

fn path_str(p: &Path) -> String {
    p.to_str().unwrap().to_string()
}

#[test]
fn render_html_through_mcp() {
    let core = TestCore::start(&[]);
    let work = work(&core);
    let t = core.agent_mcp().prepare_launch("S1", &work);
    assert_eq!(t.tools, vec!["render_html"]);
    assert_eq!(t.auto_allow, vec!["render_html"]);
    assert_eq!(t.extra_dirs, vec![drafts(&core, "S1")]);
    assert!(t.guide_text.contains("## Drawing pictures (render_html)"));

    // The guide says when to draw and where; the rules are in the description (word for word
    // in the unit tests).
    assert!(!t.guide_text.contains("Rules ("));
    assert!(t.guide_text.contains(&path_str(&drafts(&core, "S1"))));

    let mut list = mcp(
        &core,
        &t.key,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
    )
    .json();
    let description = list["result"]["tools"][0]["description"].take();
    let description = description.as_str().unwrap();
    assert!(
        description.starts_with(
            "Show a self-contained .html file as a picture in the Alweice Hub conversation."
        ),
        "{description}"
    );
    assert!(description.contains("\nRules ("), "{description}");
    assert!(
        description.ends_with("keep it\n  compact."),
        "{description}"
    );
    assert_eq!(
        list["result"],
        json!({"tools": [{
            "name": "render_html",
            "description": null,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Path of the .html file to show"},
                    "title": {"type": "string", "description": "Short title shown above the picture"},
                },
                "required": ["path"],
            },
        }]})
    );

    let flow = drafts(&core, "S1").join("flow.html");
    std::fs::write(&flow, "<h1>Hi</h1>").unwrap();
    let result = call(
        &core,
        &t.key,
        json!({"path": path_str(&flow), "title": "Flow"}),
    );
    assert_eq!(result.get("isError"), None, "{result}");
    let text = result["content"][0]["text"].as_str().unwrap();
    let id = text
        .strip_prefix("Shown in the conversation as picture ")
        .and_then(|t| t.strip_suffix('.'))
        .unwrap_or_else(|| panic!("{text}"));
    assert_eq!(id.len(), 32);
    let (session, title): (String, String) = core
        .db()
        .query_row(
            "SELECT session, title FROM pictures WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((session.as_str(), title.as_str()), ("S1", "Flow"));

    let notes = drafts(&core, "S1").join("notes.txt");
    std::fs::write(&notes, "x").unwrap();
    let result = call(&core, &t.key, json!({"path": path_str(&notes)}));
    assert_eq!(
        result,
        json!({
            "content": [{"type": "text", "text": format!("Not an .html file: {}", path_str(&notes))}],
            "isError": true,
        })
    );
}

#[test]
fn a_failed_save_through_mcp() {
    let mut core = TestCore::start(&[]);
    core.picture_save_fail = true;
    core.restart();
    let work = work(&core);
    let t = core.agent_mcp().prepare_launch("S1", &work);
    let flow = drafts(&core, "S1").join("flow.html");
    std::fs::write(&flow, "<h1>Hi</h1>").unwrap();
    let result = call(&core, &t.key, json!({"path": path_str(&flow)}));
    assert_eq!(result["isError"], true, "{result}");
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(
        text.starts_with("Alweice Hub could not save the picture: "),
        "{text}"
    );
    let n: i64 = core
        .db()
        .query_row("SELECT COUNT(*) FROM pictures", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
}

/// Stores a picture made now (by the core's clock); its id.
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

/// A new picture id: one more than the pictures there are.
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

/// The I5 script of a page, between `<!DOCTYPE html><script>` and `</script>`; and the rest.
fn split_page(body: &str) -> (&str, &str) {
    let rest = body
        .strip_prefix("<!DOCTYPE html><script>")
        .unwrap_or_else(|| panic!("{body}"));
    rest.split_once("</script>").unwrap()
}

/// The ready token in a page's script, `""` when it has none.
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
    let core = TestCore::start(&[]);
    let html = "<html><head><title>x</title></head><body><p>Hi</p></body></html>";
    let id = store(&core, html);
    let r = get(&core, &format!("/api/pictures/{id}/view?t={TOKEN}"));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_page_headers(&r, &format!("127.0.0.1:{}", core.port));
    let (script, rest) = split_page(&r.body);
    assert_eq!(ready_token(script), TOKEN);
    assert!(script.contains("alweice-picture"));
    // It answers the card's ping after each load (I5); web/tests/picture-frame.test.ts runs it.
    assert!(script.contains(r#""alweice-picture-ping""#));
    assert_eq!(rest, format!("{VIEWPORT}{html}"));
}

#[test]
fn picture_page_viewport_and_token() {
    let core = TestCore::start(&[]);
    let html = r#"<META NAME="Viewport" content="width=500"><p>x</p>"#;
    let id = store(&core, html);
    let r = get(&core, &format!("/api/pictures/{id}/view?t={TOKEN}"));
    assert_eq!(r.status, 200, "{}", r.body);
    let (_, rest) = split_page(&r.body);
    assert_eq!(rest, html);

    let fifteen = "A".repeat(15);
    let sixty_five = "A".repeat(65);
    let sixty_four = "A".repeat(64);
    for (query, token) in [
        ("".to_string(), ""),
        (format!("?t={fifteen}"), ""),
        (format!("?t={sixty_five}"), ""),
        ("?t=Abc123Abc123Abc12-".to_string(), ""),
        ("?t=Abc123Abc123Abc12%22".to_string(), ""),
        (format!("?x=1&t={TOKEN}"), TOKEN),
        (format!("?t={sixty_four}"), sixty_four.as_str()),
    ] {
        let r = get(&core, &format!("/api/pictures/{id}/view{query}"));
        assert_eq!(r.status, 200, "{query}: {}", r.body);
        let (script, _) = split_page(&r.body);
        assert_eq!(ready_token(script), token, "{query}");
    }
}

#[test]
fn picture_page_csp_follows_the_host() {
    let mut core = TestCore::start(&[]);
    core.proxy_origins = vec![hub_core::config::ProxyOrigin::parse("https://hub.example").unwrap()];
    core.restart();
    let id = store(&core, "<p>x</p>");
    let bearer = core.bearer();
    let r = core.req(
        "GET",
        &format!("/api/pictures/{id}/view"),
        &[("Host", "hub.example"), ("Authorization", &bearer)],
        None,
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_page_headers(&r, "hub.example");
}

#[test]
fn picture_page_expired_missing_and_signed_out() {
    let core = TestCore::start(&[]);
    let id = store(&core, "<p>x</p>");
    let host = format!("127.0.0.1:{}", core.port);
    let view = format!("/api/pictures/{id}/view?t={TOKEN}");

    core.clock.advance(30 * 86_400);
    assert_eq!(get(&core, &view).status, 200);
    core.clock.advance(1);
    let expired = |r: &Resp, token: &str| {
        assert_eq!(r.status, 404, "{}", r.body);
        assert_page_headers(r, &host);
        let (script, rest) = split_page(&r.body);
        assert_eq!(ready_token(script), token);
        assert!(rest.contains("Picture expired"), "{rest}");
    };
    expired(&get(&core, &view), TOKEN);
    expired(
        &get(&core, &format!("/api/pictures/{}/view", "0".repeat(32))),
        "",
    );
    for bad in ["ABC", "0123456789ABCDEF0123456789ABCDEF", &"0".repeat(33)] {
        expired(
            &get(&core, &format!("/api/pictures/{bad}/view?t={TOKEN}")),
            TOKEN,
        );
    }

    core.set_password("a test password");
    let fresh = store(&core, "<p>y</p>");
    let r = core.get(&format!("/api/pictures/{fresh}/view"));
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "UNAUTHORIZED");
}

#[test]
fn picture_status() {
    let core = TestCore::start(&[]);
    let id = store(&core, "<p>x</p>");
    let r = get(&core, &format!("/api/pictures/{id}"));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({"id": id}));

    let not_found = |r: Resp| {
        assert_eq!(r.status, 404, "{}", r.body);
        assert_eq!(r.code(), "NOT_FOUND");
    };
    not_found(get(&core, &format!("/api/pictures/{}", "0".repeat(32))));
    not_found(get(&core, "/api/pictures/ABC"));
    core.clock.advance(30 * 86_400 + 1);
    not_found(get(&core, &format!("/api/pictures/{id}")));

    core.set_password("a test password");
    let fresh = store(&core, "<p>y</p>");
    let r = core.get(&format!("/api/pictures/{fresh}"));
    assert_eq!(r.status, 401, "{}", r.body);
}

#[test]
fn test_route_stores_a_picture() {
    let core = TestCore::start(&[]);
    let bearer = core.bearer();
    let post = |body: &Value| {
        core.req(
            "POST",
            "/api/test/pictures",
            &[("Authorization", &bearer), JSON],
            Some(&body.to_string()),
        )
    };
    let r = post(&json!({
        "session": "S9", "path": "C:\\d\\flow.html", "title": "Flow", "html": "<p>x</p>",
        "createdAt": null,
    }));
    assert_eq!(r.status, 200, "{}", r.body);
    let id = r.json()["id"].as_str().unwrap().to_string();
    assert_eq!(id.len(), 32);
    assert!(
        id.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    assert_eq!(get(&core, &format!("/api/pictures/{id}")).status, 200);
    let page = get(&core, &format!("/api/pictures/{id}/view"));
    assert_eq!(page.status, 200);
    assert!(page.body.ends_with("<p>x</p>"), "{}", page.body);
    let row: (String, String, Option<String>, i64) = core
        .db()
        .query_row(
            "SELECT session, path, title, created_at FROM pictures WHERE id = ?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        row,
        (
            "S9".into(),
            "C:\\d\\flow.html".into(),
            Some("Flow".into()),
            core.clock.now() * 1000
        )
    );

    let old = (core.clock.now() - 31 * 86_400) * 1000;
    let r = post(&json!({
        "session": "S9", "path": "p.html", "title": null, "html": "<p>y</p>", "createdAt": old,
    }));
    assert_eq!(r.status, 200, "{}", r.body);
    let id = r.json()["id"].as_str().unwrap().to_string();
    assert_eq!(get(&core, &format!("/api/pictures/{id}")).status, 404);

    for bad in [
        json!({"path": "p", "html": "x"}),
        json!({"session": "S", "path": "p", "html": 3}),
        json!({"session": "S", "path": "p", "html": "x", "title": 1}),
        json!({"session": "S", "path": "p", "html": "x", "createdAt": "now"}),
        json!([]),
    ] {
        let r = post(&bad);
        assert_eq!(r.status, 400, "{bad}: {}", r.body);
        assert_eq!(r.code(), "BAD_REQUEST", "{bad}");
    }
}
