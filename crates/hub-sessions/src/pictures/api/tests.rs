use hub_base::clock::Clock;
use hub_base::testing::Resp;

use super::*;
use crate::testing::alone::Alone;

const HOST: &str = "127.0.0.1:0";

const TOKEN: &str = "Abc123Abc123Abc123";

const KEPT_SECS: i64 = 30 * 86_400;

fn store(alone: &Alone, html: &str) -> String {
    let id = "abc".repeat(11)[..32].to_string();
    let sql = "INSERT INTO pictures (id, session, title, path, html, created_at)
               VALUES (?1, 'S1', NULL, 'p.html', ?2, ?3)";
    let row = rusqlite::params![id, html.as_bytes(), alone.clock.now() * 1000];
    alone.conn().execute(sql, row).unwrap();
    id
}

async fn view_at(alone: &Alone, host: &str, id: &str, query: &str) -> Resp {
    let path = format!("/api/pictures/{id}/view{query}");
    alone.send("GET", &path, &[("host", host)], "").await
}

async fn view(alone: &Alone, id: &str, query: &str) -> Resp {
    view_at(alone, HOST, id, query).await
}

fn picture_csp(host: &str) -> String {
    format!(
        "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline' \
         http://{host}/picture-lib/ https://{host}/picture-lib/; style-src 'unsafe-inline'; \
         img-src data: blob:; font-src data:; media-src data: blob:; connect-src 'none'; \
         frame-src 'none'; worker-src 'none'; form-action 'none'; base-uri 'none'; \
         frame-ancestors http://{host} https://{host}"
    )
}

fn assert_page_headers(answer: &Resp, host: &str) {
    for (name, value) in [
        ("content-type", "text/html; charset=utf-8"),
        ("content-security-policy", &picture_csp(host)),
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
    ] {
        assert_eq!(answer.all(name), [value], "{name}");
    }
}

fn token_and_page(body: &str) -> (&str, &str) {
    let rest = body.strip_prefix("<!DOCTYPE html><script>").unwrap();
    let (script, page) = rest.split_once("</script>").unwrap();
    let token = script.split_once("var T = \"").unwrap().1;
    (token.split_once('"').unwrap().0, page)
}

#[tokio::test]
async fn a_page_with_a_viewport_gets_no_other_and_only_a_good_token_is_used() {
    let alone = Alone::start().await;
    let html = r#"<META NAME="Viewport" content="width=500"><p>x</p>"#;
    let id = store(&alone, html);
    let of_length = |n: usize| "A".repeat(n);
    for (query, token) in [
        (String::new(), String::new()),
        (format!("?t={TOKEN}"), TOKEN.to_string()),
        (format!("?t={}", of_length(15)), String::new()),
        (format!("?t={}", of_length(65)), String::new()),
        ("?t=Abc123Abc123Abc12-".to_string(), String::new()),
        ("?t=Abc123Abc123Abc12%22".to_string(), String::new()),
        (format!("?x=1&t={TOKEN}"), TOKEN.to_string()),
        (format!("?t={}", of_length(64)), of_length(64)),
    ] {
        let answer = view(&alone, &id, &query).await;
        assert_eq!(answer.status, 200, "{query}");
        assert_eq!(token_and_page(&answer.body), (&*token, html), "{query}");
    }
}

#[tokio::test]
async fn the_policy_of_a_page_follows_the_host() {
    let alone = Alone::start().await;
    let id = store(&alone, "<p>x</p>");
    for host in [HOST, "localhost:0"] {
        let answer = view_at(&alone, host, &id, "").await;
        assert_eq!(answer.status, 200, "{host}");
        assert_page_headers(&answer, host);
    }
}

#[tokio::test]
async fn a_page_expires_and_a_missing_one_looks_the_same() {
    let alone = Alone::start().await;
    let id = store(&alone, "<p>x</p>");
    let query = format!("?t={TOKEN}");
    alone.clock.advance(KEPT_SECS);
    assert_eq!(view(&alone, &id, &query).await.status, 200);
    alone.clock.advance(1);
    let zeros = "0".repeat(33);
    for (id, query, token) in [
        (id.as_str(), query.as_str(), TOKEN),
        (&zeros[..32], "", ""),
        ("ABC", &query, TOKEN),
        ("0123456789ABCDEF0123456789ABCDEF", &query, TOKEN),
        (&zeros, &query, TOKEN),
    ] {
        let answer = view(&alone, id, query).await;
        assert_eq!(answer.status, 404, "{id}");
        assert_page_headers(&answer, HOST);
        let (used, page) = token_and_page(&answer.body);
        assert_eq!(used, token, "{id}");
        assert!(page.contains("Picture expired"), "{page}");
    }
}

#[tokio::test]
async fn whether_a_picture_is_still_there() {
    let alone = Alone::start().await;
    let id = store(&alone, "<p>x</p>");
    let status = async |id: &str| alone.ask("GET", &format!("/api/pictures/{id}"), "").await;
    let refused = async |id: &str| {
        let answer = status(id).await;
        (answer.status, answer.code())
    };
    let answer = status(&id).await;
    assert_eq!((answer.status, answer.json()), (200, json!({"id": id})));
    let not_found = (404, "NOT_FOUND".to_string());
    assert_eq!(refused(&"0".repeat(32)).await, not_found);
    assert_eq!(refused("ABC").await, not_found);
    alone.clock.advance(KEPT_SECS + 1);
    assert_eq!(refused(&id).await, not_found);
}
