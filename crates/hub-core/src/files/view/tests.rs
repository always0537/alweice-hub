use super::{Grant, MAX_TOKENS, PathStyle, TOKEN_LIFE_SECS, ViewTokens, path_of, view_url};

const NOW: i64 = 1_800_000_000;

fn grant(device: &str) -> Grant {
    Grant {
        id_hash: device.to_string(),
        machine: "local".to_string(),
        style: PathStyle::Linux,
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
