use std::io;

use axum::body::Bytes;
use futures_util::stream;

use super::{
    Grant, MAX_TOKENS, NotKept, PathStyle, TOKEN_LIFE_SECS, ViewTokens, page_path, path_of,
    read_text, view_url,
};

const NOW: i64 = 1_800_000_000;
const PAGE: &str = "/home/wc/index.html";

fn grant(device: &str) -> Grant {
    Grant {
        id_hash: device.to_string(),
        machine: "local".to_string(),
        style: PathStyle::Linux,
        path: PAGE.to_string(),
    }
}

#[test]
fn a_token_is_32_hex_characters() {
    let tokens = ViewTokens::default();
    let token = tokens.issue(grant("d1"), NOW);
    assert_eq!(token.len(), 32);
    assert!(token.bytes().all(|b| b.is_ascii_hexdigit()), "{token}");
    assert_eq!(tokens.get(&token, NOW), Some(grant("d1")));
}

#[test]
fn the_first_issued_goes_when_one_more_than_the_most_is_issued() {
    let tokens = ViewTokens::default();
    let issued: Vec<String> = (0..=MAX_TOKENS)
        .map(|_| tokens.issue(grant("d1"), NOW))
        .collect();
    assert_eq!(issued.len(), 51);
    assert_eq!(tokens.get(&issued[0], NOW), None);
    assert!(!tokens.renew(&issued[0], "d1", NOW));
    for token in &issued[1..] {
        assert!(tokens.get(token, NOW).is_some(), "{token}");
        assert!(tokens.renew(token, "d1", NOW), "{token}");
    }
}

#[test]
fn the_most_counts_every_device_together() {
    let tokens = ViewTokens::default();
    let first = tokens.issue(grant("d1"), NOW);
    for i in 1..MAX_TOKENS {
        tokens.issue(grant(&format!("d{}", i % 3 + 2)), NOW);
    }
    assert!(tokens.get(&first, NOW).is_some());
    tokens.issue(grant("d9"), NOW);
    assert_eq!(tokens.get(&first, NOW), None);
}

#[test]
fn expired_tokens_are_cleared_before_the_most_is_counted() {
    let tokens = ViewTokens::default();
    let kept = tokens.issue(grant("d1"), NOW);
    for _ in 0..MAX_TOKENS - 1 {
        tokens.issue(grant("d1"), NOW);
    }
    assert!(tokens.renew(&kept, "d1", NOW + 100));
    let later = NOW + TOKEN_LIFE_SECS + 1;
    tokens.issue(grant("d1"), later);
    assert!(tokens.get(&kept, later).is_some());
}

#[test]
fn a_token_lives_120_seconds_from_its_last_renewal() {
    let tokens = ViewTokens::default();
    let token = tokens.issue(grant("d1"), NOW);
    assert!(tokens.get(&token, NOW + TOKEN_LIFE_SECS - 1).is_some());
    assert!(tokens.renew(&token, "d1", NOW + 100));
    assert!(tokens.get(&token, NOW + 200).is_some());
    assert_eq!(tokens.get(&token, NOW + 220), None);
    assert!(!tokens.renew(&token, "d1", NOW + 220));
}

#[test]
fn only_the_device_it_was_issued_to_renews_it() {
    let tokens = ViewTokens::default();
    let token = tokens.issue(grant("d1"), NOW);
    assert!(!tokens.renew(&token, "d2", NOW + 100));
    assert_eq!(tokens.get(&token, NOW + TOKEN_LIFE_SECS), None);
    assert!(!tokens.renew("0".repeat(32).as_str(), "d1", NOW));
}

#[test]
fn windows_paths_get_forward_slashes() {
    assert_eq!(
        view_url("t", r"C:\Users\wc\index.html", PathStyle::Windows),
        "/files-view/t/C:/Users/wc/index.html"
    );
    assert_eq!(
        view_url("t", r"\\server\share\x.html", PathStyle::Windows),
        "/files-view/t//server/share/x.html"
    );
    assert_eq!(
        path_of("C:/Users/wc/index.html", PathStyle::Windows).as_deref(),
        Some("C:/Users/wc/index.html")
    );
    assert_eq!(
        path_of("/server/share/x.html", PathStyle::Windows).as_deref(),
        Some("//server/share/x.html")
    );
}

#[test]
fn linux_paths_keep_their_backslashes() {
    assert_eq!(
        view_url("t", "/home/wc/a b/index.html", PathStyle::Linux),
        "/files-view/t/home/wc/a%20b/index.html"
    );
    assert_eq!(
        path_of("home/wc/a%20b/index.html", PathStyle::Linux).as_deref(),
        Some("/home/wc/a b/index.html")
    );
    assert_eq!(
        view_url("t", r"/home/wc/a\b.html", PathStyle::Linux),
        "/files-view/t/home/wc/a%5Cb.html"
    );
}

#[test]
fn every_byte_but_the_unreserved_and_colon_is_encoded() {
    assert_eq!(
        view_url("t", "/x/a #?%:~-_.b/報告.html", PathStyle::Linux),
        "/files-view/t/x/a%20%23%3F%25:~-_.b/%E5%A0%B1%E5%91%8A.html"
    );
}

#[test]
fn an_address_decodes_back_to_its_path() {
    let cases = [
        ("/home/wc/a b/#1 ?x%41 報告.html", PathStyle::Linux),
        (r"/home/wc/a\b", PathStyle::Linux),
        (r"C:\Users\wc\a b\報告#1.html", PathStyle::Windows),
        (r"\\server\share\a%20b.html", PathStyle::Windows),
    ];
    for (path, style) in cases {
        let url = view_url("t", path, style);
        let rest = url.strip_prefix("/files-view/t/").unwrap();
        let expected = match style {
            PathStyle::Windows => path.replace('\\', "/"),
            PathStyle::Linux => path.to_string(),
        };
        assert_eq!(
            path_of(rest, style).as_deref(),
            Some(expected.as_str()),
            "{url}"
        );
    }
}

#[test]
fn a_stray_percent_stays_and_bytes_that_are_not_utf8_do_not_decode() {
    assert_eq!(
        path_of("a%zz%4", PathStyle::Linux).as_deref(),
        Some("/a%zz%4")
    );
    assert_eq!(path_of("a%FF", PathStyle::Linux), None);
}

#[test]
fn the_os_string_picks_the_spelling() {
    assert_eq!(PathStyle::of_os("windows"), PathStyle::Windows);
    assert_eq!(PathStyle::of_os("linux"), PathStyle::Linux);
}

#[test]
fn the_texts_kept_have_a_limit() {
    const LIMIT: usize = 10;
    let tokens = ViewTokens::default();
    let keep = |token: &str, text: &'static str, now: i64| {
        tokens.keep_text(token, "d1", Bytes::from_static(text.as_bytes()), LIMIT, now)
    };
    let text = |token: &str, now: i64| tokens.text(token, PAGE, now);
    let a = tokens.issue(grant("d1"), NOW);
    let b = tokens.issue(grant("d1"), NOW);
    assert_eq!(keep(&a, "aaaaaa", NOW), Ok(()));
    assert_eq!(keep(&b, "bbbbb", NOW), Err(NotKept::Full));
    assert_eq!(text(&a, NOW).as_deref(), Some(&b"aaaaaa"[..]));
    assert_eq!(text(&b, NOW), None);
    assert_eq!(keep(&b, "bbbb", NOW), Ok(()));

    assert_eq!(keep(&a, "AAAAAA", NOW), Ok(()));
    assert_eq!(keep(&a, "aaaaaaa", NOW), Err(NotKept::Full));
    assert_eq!(text(&a, NOW).as_deref(), Some(&b"AAAAAA"[..]));
    assert_eq!(text(&b, NOW).as_deref(), Some(&b"bbbb"[..]));

    assert!(tokens.renew(&b, "d1", NOW + 100));
    let later = NOW + TOKEN_LIFE_SECS;
    assert_eq!(text(&a, later), None);
    assert_eq!(keep(&a, "", later), Err(NotKept::Gone));
    assert_eq!(keep(&b, "bbbbbbbbbb", later), Ok(()));
}

#[test]
fn a_token_pushed_out_takes_its_text_with_it() {
    let tokens = ViewTokens::default();
    let full = || Bytes::from_static(b"0123456789");
    let first = tokens.issue(grant("d1"), NOW);
    assert_eq!(tokens.keep_text(&first, "d1", full(), 10, NOW), Ok(()));
    let mut last = String::new();
    for _ in 0..MAX_TOKENS {
        last = tokens.issue(grant("d1"), NOW);
    }
    assert_eq!(tokens.keep_text(&last, "d1", full(), 10, NOW), Ok(()));
}

#[test]
fn a_text_neither_renews_its_token_nor_comes_from_another_device() {
    let tokens = ViewTokens::default();
    let token = tokens.issue(grant("d1"), NOW);
    let keep = |device: &str, now: i64| {
        tokens.keep_text(&token, device, Bytes::from_static(b"x"), 10, now)
    };
    assert_eq!(keep("d2", NOW), Err(NotKept::Gone));
    assert_eq!(tokens.text(&token, PAGE, NOW), None);
    assert_eq!(keep("d1", NOW + 100), Ok(()));
    assert_eq!(tokens.get(&token, NOW + TOKEN_LIFE_SECS), None);
}

#[test]
fn the_page_itself_and_nothing_else() {
    let cases = [
        (
            "local",
            PathStyle::Windows,
            r"C:\a\b.html",
            "C:/a/b.html",
            "C:/a/c.html",
        ),
        (
            "local",
            PathStyle::Windows,
            r"\\server\share\x.html",
            "/server/share/x.html",
            "server/share/x.html",
        ),
        (
            "local",
            PathStyle::Linux,
            "/home/wc/a b/報告.html",
            "home/wc/a%20b/%E5%A0%B1%E5%91%8A.html",
            "home/wc/a%20b/style.css",
        ),
        (
            "m1",
            PathStyle::Windows,
            r"D:\r\index.html",
            "D:/r/index.html",
            "C:/r/index.html",
        ),
        (
            "m1",
            PathStyle::Linux,
            r"/r/a\b.html",
            "r/a%5Cb.html",
            "r/a/b.html",
        ),
    ];
    for (machine, style, path, page, other) in cases {
        let tokens = ViewTokens::default();
        let token = tokens.issue(
            Grant {
                id_hash: "d1".to_string(),
                machine: machine.to_string(),
                style,
                path: page_path(path, style),
            },
            NOW,
        );
        let text = Bytes::from_static(b"new");
        assert_eq!(tokens.keep_text(&token, "d1", text, 10, NOW), Ok(()));
        let read = |rest: &str| tokens.text(&token, &path_of(rest, style).unwrap(), NOW);
        assert_eq!(read(page).as_deref(), Some(&b"new"[..]), "{path}");
        assert_eq!(read(other), None, "{path}");
    }
}

#[tokio::test]
async fn a_text_is_read_up_to_its_limit() {
    let read = |chunks: Vec<io::Result<&'static str>>| async {
        let data = chunks.into_iter().map(|c| c.map(Bytes::from));
        read_text(stream::iter(data), 6).await.map_err(|e| e.code)
    };
    assert_eq!(read(vec![]).await.as_deref(), Ok(&b""[..]));
    assert_eq!(
        read(vec![Ok("abc"), Ok("def")]).await.as_deref(),
        Ok(&b"abcdef"[..])
    );
    assert_eq!(
        read(vec![Ok("abc"), Ok("defg")]).await,
        Err("PAYLOAD_TOO_LARGE")
    );
    let stopped = Err(io::ErrorKind::TimedOut.into());
    assert_eq!(read(vec![Ok("abc"), stopped]).await, Err("FAILED"));
}

mod asked {
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use axum::http::HeaderMap;
    use axum::response::{IntoResponse, Response};
    use hub_base::auth::{LOGOUT_PATH, set_password};
    use hub_base::lock::LOCK_PATH;
    use hub_base::testing::{App, JSON, PASSWORD, Resp};
    use serde_json::json;

    use super::super::{EXPIRED, PathStyle, RENEW_PATH, TEXT_PATH, TOKEN_PATH, view_url};
    use crate::RemoteFiles;
    use crate::rig::{Rig, text};

    async fn signed_in(rig: &Rig) -> (App, String) {
        set_password(&mut rig.db(), PASSWORD).unwrap();
        let app = rig.app();
        let cookie = app.sign_in().await;
        (app, cookie)
    }

    async fn post(app: &App, auth: &[(&str, &str)], path: &str, body: serde_json::Value) -> Resp {
        let headers = [auth, &[JSON]].concat();
        app.req("POST", path, &headers, body.to_string()).await
    }

    async fn preview_on(app: &App, cookie: &str, machine: &str, path: &str) -> (String, String) {
        let body = json!({ "machine": machine, "path": path });
        let r = post(app, &[("Cookie", cookie)], TOKEN_PATH, body).await;
        assert_eq!(r.status, 200, "{}", r.body);
        let part = |name: &str| r.json()[name].as_str().unwrap().to_string();
        (part("token"), part("url"))
    }

    async fn preview(app: &App, cookie: &str, path: &Path) -> (String, String) {
        preview_on(app, cookie, "local", &text(path)).await
    }

    async fn end_by(app: &App, cookie: &str, route: &str) {
        let r = app.as_browser("POST", route, cookie).await;
        assert_eq!(r.status, 204, "{route}: {}", r.body);
    }

    async fn put_text(app: &App, auth: &[(&str, &str)], token: &str, text: &[u8]) -> Resp {
        let upload = [
            ("X-Alweice-Upload", "1"),
            ("Content-Type", "application/octet-stream"),
        ];
        let headers = [auth, &upload].concat();
        let path = format!("{TEXT_PATH}?token={token}");
        app.req("PUT", &path, &headers, text.to_vec()).await
    }

    async fn hand_in(app: &App, cookie: &str, token: &str, text: &[u8]) {
        let r = put_text(app, &[("Cookie", cookie)], token, text).await;
        assert_eq!(r.status, 204, "{}", r.body);
        assert_eq!(r.header("cache-control"), Some("no-store"));
    }

    async fn assert_shows(app: &App, url: &str, text: &str) {
        let r = app.get(url).await;
        assert_eq!((r.status, r.body.as_str()), (200, text), "{url}");
    }

    #[track_caller]
    fn assert_refused(r: &Resp, status: u16, code: &str) {
        assert_eq!(r.status, status, "{}", r.body);
        assert_eq!(r.code(), code);
    }

    #[track_caller]
    fn assert_expired(app: &App, r: &Resp) {
        assert_eq!((r.status, r.body.as_str()), (403, EXPIRED));
        let kind = r.header("content-type");
        assert_eq!(kind, Some("text/plain; charset=utf-8"));
        let host = format!("127.0.0.1:{}", app.port);
        let policy = format!(
            "sandbox allow-scripts allow-popups allow-popups-to-escape-sandbox; \
             default-src * data: blob: 'unsafe-inline' 'unsafe-eval'; \
             frame-ancestors http://{host} https://{host}"
        );
        assert_eq!(r.all("content-security-policy"), [policy]);
        assert_eq!(r.all("cache-control"), ["no-store"]);
        assert_eq!(r.header("referrer-policy"), Some("no-referrer"));
        assert_eq!(r.header("access-control-allow-origin"), None);
    }

    #[tokio::test]
    async fn a_token_is_for_a_browser_only() {
        let rig = Rig::new();
        let (app, _) = signed_in(&rig).await;
        let bearer = app.bearer();
        let token = ("Authorization", bearer.as_str());
        let bodies = [
            (
                TOKEN_PATH,
                json!({ "machine": "local", "path": rig.at("a.html") }),
            ),
            (RENEW_PATH, json!({ "token": "0".repeat(32) })),
        ];
        for (path, body) in bodies {
            for auth in [&[token][..], &[token, ("X-Alweice-Via", "browser")]] {
                let r = post(&app, auth, path, body.clone()).await;
                assert_refused(&r, 403, "BROWSER_ONLY");
            }
            let r = post(&app, &[], path, body).await;
            assert_refused(&r, 401, "UNAUTHORIZED");
        }
    }

    #[derive(Default)]
    struct FakeRemote {
        asked: Mutex<Vec<(String, String, HeaderMap)>>,
    }

    #[async_trait]
    impl RemoteFiles for FakeRemote {
        fn style_of(&self, _machine: &str) -> Result<PathStyle, Response> {
            Ok(PathStyle::Linux)
        }

        async fn get(&self, machine: &str, rest: &str, extra: HeaderMap) -> Response {
            let asked = (machine.to_string(), rest.to_string(), extra);
            self.asked.lock().unwrap().push(asked);
            "from there".into_response()
        }
    }

    #[tokio::test]
    async fn a_remote_path_goes_into_the_address_as_it_is() {
        let remote = Arc::new(FakeRemote::default());
        let rig = Rig::with_remote(remote.clone());
        let (app, cookie) = signed_in(&rig).await;
        let (token, url) = preview_on(&app, &cookie, "m1", "/home/wc/a b/../x.html").await;
        assert_eq!(url, format!("/files-view/{token}/home/wc/a%20b/../x.html"));
        assert!(remote.asked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_remote_is_asked_for_its_raw_file_as_a_browsers_read() {
        let remote = Arc::new(FakeRemote::default());
        let rig = Rig::with_remote(remote.clone());
        let (app, cookie) = signed_in(&rig).await;
        let (_, url) = preview_on(&app, &cookie, "m1", "/home/wc/a b/報告#1?.html").await;
        let r = app
            .req("GET", &url, &[("Cookie", &cookie)], Vec::new())
            .await;
        assert_eq!((r.status, r.body.as_str()), (200, "from there"));

        let asked = remote.asked.lock().unwrap();
        let [(machine, rest, extra)] = &asked[..] else {
            panic!("{asked:?}");
        };
        assert_eq!(machine, "m1");
        let path = "%2Fhome%2Fwc%2Fa%20b%2F%E5%A0%B1%E5%91%8A%231%3F%2Ehtml";
        assert_eq!(*rest, format!("files/raw?path={path}"));
        let headers: Vec<_> = extra
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_bytes()))
            .collect();
        assert_eq!(headers, [("x-alweice-via", &b"browser"[..])]);
    }

    #[tokio::test]
    async fn relative_links_reach_any_file_of_the_machine() {
        let rig = Rig::new();
        let (app, cookie) = signed_in(&rig).await;
        let page = rig.file("report/index.html", b"<p>");
        rig.file("report/style.css", b"p{}");
        rig.file("assets/logo.png", b"\x89PNG");
        let notes = rig.file("other/notes.txt", b"notes");
        let (token, url) = preview(&app, &cookie, &page).await;
        let dir = url.rsplit_once('/').unwrap().0;
        let up = dir.rsplit_once('/').unwrap().0;
        let other = view_url(&token, &rig.normalized(&notes), PathStyle::here());
        for (url, kind, bytes) in [
            (format!("{dir}/style.css"), "text/css", &b"p{}"[..]),
            (format!("{up}/assets/logo.png"), "image/png", b"\x89PNG"),
            (other, "text/plain", b"notes"),
        ] {
            let r = app.get(&url).await;
            assert_eq!(r.status, 200, "{url}: {}", r.body);
            assert_eq!(r.header("content-type"), Some(kind), "{url}");
            assert_eq!(r.bytes, bytes, "{url}");
        }
    }

    #[tokio::test]
    async fn a_cookie_neither_helps_nor_hinders() {
        let rig = Rig::new();
        let (app, cookie) = signed_in(&rig).await;
        let other = app.sign_in().await;
        let (_, url) = preview(&app, &cookie, &rig.file("a.html", b"a")).await;
        let read = |cookie| app.as_browser("GET", &url, cookie);
        for cookie in [&cookie, &other] {
            let r = read(cookie).await;
            assert_eq!((r.status, r.body.as_str()), (200, "a"));
        }
        end_by(&app, &cookie, LOCK_PATH).await;
        assert_expired(&app, &read(&other).await);
    }

    #[tokio::test]
    async fn the_last_text_counts() {
        let rig = Rig::new();
        let (app, cookie) = signed_in(&rig).await;
        let file = rig.file("a.html", b"disk");
        let (token, url) = preview(&app, &cookie, &file).await;
        for text in ["one", "two", ""] {
            hand_in(&app, &cookie, &token, text.as_bytes()).await;
            assert_shows(&app, &url, text).await;
        }
        let (_, again) = preview(&app, &cookie, &file).await;
        assert_shows(&app, &again, "disk").await;
    }

    #[tokio::test]
    async fn text_is_taken_from_a_browser_only() {
        let rig = Rig::new();
        let (app, cookie) = signed_in(&rig).await;
        let (token, url) = preview(&app, &cookie, &rig.file("a.html", b"disk")).await;
        let bearer = app.bearer();
        let bearer = ("Authorization", bearer.as_str());
        for auth in [&[bearer][..], &[bearer, ("X-Alweice-Via", "browser")]] {
            let r = put_text(&app, auth, &token, b"new").await;
            assert_refused(&r, 403, "BROWSER_ONLY");
        }
        let r = put_text(&app, &[], &token, b"new").await;
        assert_refused(&r, 401, "UNAUTHORIZED");
        assert_shows(&app, &url, "disk").await;

        end_by(&app, &cookie, LOCK_PATH).await;
        let r = put_text(&app, &[("Cookie", &cookie)], &token, b"new").await;
        assert_refused(&r, 423, "LOCKED");
    }

    #[tokio::test]
    async fn text_must_be_utf8() {
        let rig = Rig::new();
        let (app, cookie) = signed_in(&rig).await;
        let (token, url) = preview(&app, &cookie, &rig.at("a.html")).await;
        hand_in(&app, &cookie, &token, b"kept").await;
        let big5 = b"\xb3\xf8";
        let r = put_text(&app, &[("Cookie", &cookie)], &token, big5).await;
        assert_refused(&r, 400, "BAD_REQUEST");
        assert_shows(&app, &url, "kept").await;
    }

    #[tokio::test]
    async fn a_renewed_token_keeps_its_text() {
        for route in [LOCK_PATH, LOGOUT_PATH] {
            let rig = Rig::new();
            let (app, cookie) = signed_in(&rig).await;
            let (token, url) = preview(&app, &cookie, &rig.at("a.html")).await;
            hand_in(&app, &cookie, &token, b"new").await;
            rig.clock.advance(100);
            let body = json!({ "token": token });
            let r = post(&app, &[("Cookie", &cookie)], RENEW_PATH, body).await;
            assert_eq!(r.status, 204, "{}", r.body);
            rig.clock.advance(100);
            assert_shows(&app, &url, "new").await;
            end_by(&app, &cookie, route).await;
            assert_expired(&app, &app.get(&url).await);
        }
    }
}
