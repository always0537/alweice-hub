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
    // All in the same second: the order they were issued in decides, not the time.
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
    // Issued first, renewed since: were the expired ones counted, it would be the one to go.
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

    // Its own old text is not counted, and stays when the new one does not fit.
    assert_eq!(keep(&a, "AAAAAA", NOW), Ok(()));
    assert_eq!(keep(&a, "aaaaaaa", NOW), Err(NotKept::Full));
    assert_eq!(text(&a, NOW).as_deref(), Some(&b"AAAAAA"[..]));
    assert_eq!(text(&b, NOW).as_deref(), Some(&b"bbbb"[..]));

    // `a` expires, `b` was renewed: only `b` still counts.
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
