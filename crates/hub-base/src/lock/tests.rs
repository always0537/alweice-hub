use super::device::{MAX_NAME_CHARS, PasskeyOrigin, device_name, passkey_origin, truncate_name};
use crate::config::ProxyOrigin;

#[test]
fn device_names() {
    let cases = [
        (
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            "Chrome on Windows",
        ),
        (
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0",
            "Edge on Windows",
        ),
        (
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:133.0) Gecko/20100101 Firefox/133.0",
            "Firefox on Windows",
        ),
        (
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15",
            "Safari on Mac",
        ),
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1",
            "Safari on iPhone",
        ),
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/131.0.6778.73 Mobile/15E148 Safari/604.1",
            "Chrome on iPhone",
        ),
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) EdgiOS/131.0.2903.68 Version/18.0 Mobile/15E148 Safari/604.1",
            "Edge on iPhone",
        ),
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) FxiOS/133.0 Mobile/15E148 Safari/605.1.15",
            "Firefox on iPhone",
        ),
        (
            "Mozilla/5.0 (iPad; CPU OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1",
            "Safari on iPad",
        ),
        (
            "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36",
            "Chrome on Android",
        ),
        (
            "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36 EdgA/131.0.0.0",
            "Edge on Android",
        ),
        (
            "Mozilla/5.0 (Android 14; Mobile; rv:133.0) Gecko/133.0 Firefox/133.0",
            "Firefox on Android",
        ),
        (
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            "Chrome on Linux",
        ),
        ("curl/8.5.0", "Browser on Unknown OS"),
        ("", "Browser on Unknown OS"),
    ];
    for (ua, name) in cases {
        assert_eq!(device_name(ua), name, "{ua}");
    }
    // Names are cut by characters, not bytes.
    let long = "裝".repeat(MAX_NAME_CHARS + 5);
    assert_eq!(truncate_name(&long), "裝".repeat(MAX_NAME_CHARS));
    assert_eq!(truncate_name("Chrome on Windows"), "Chrome on Windows");
}

fn proxies(raws: &[&str]) -> Vec<ProxyOrigin> {
    raws.iter()
        .map(|r| ProxyOrigin::parse(r).unwrap())
        .collect()
}

#[test]
fn passkey_origins() {
    let port = 7801;
    let p = proxies(&[
        "https://hub.example.ts.net",
        "https://hub.example:8443",
        "http://mypc.lan:8080",
        "http://192.168.1.103:8080",
        "https://10.0.0.5",
    ]);
    let yes = |origin: &str, rp_id: &str| PasskeyOrigin::Yes {
        origin: origin.to_string(),
        rp_id: rp_id.to_string(),
    };
    for (host, expected) in [
        ("localhost:7801", yes("http://localhost:7801", "localhost")),
        ("LocalHost:7801", yes("http://localhost:7801", "localhost")),
        ("127.0.0.1:7801", PasskeyOrigin::UseLocalhost),
        (
            "hub.example.ts.net",
            yes("https://hub.example.ts.net", "hub.example.ts.net"),
        ),
        (
            "hub.example.ts.net:443",
            yes("https://hub.example.ts.net", "hub.example.ts.net"),
        ),
        (
            "Hub.Example:8443",
            yes("https://hub.example:8443", "hub.example"),
        ),
        ("mypc.lan:8080", PasskeyOrigin::NeedsHttps),
        ("192.168.1.103:8080", PasskeyOrigin::NeedsHostname),
        ("10.0.0.5", PasskeyOrigin::NeedsHostname),
        // Not an accepted Host (the guard refuses these).
        ("other.example", PasskeyOrigin::NeedsHttps),
        ("hub.example", PasskeyOrigin::NeedsHttps),
    ] {
        assert_eq!(passkey_origin(Some(host), port, &p), expected, "{host}");
    }
    assert_eq!(passkey_origin(None, port, &p), PasskeyOrigin::NeedsHttps);

    let available: Vec<&str> = [
        yes("http://localhost:1", "localhost"),
        PasskeyOrigin::UseLocalhost,
        PasskeyOrigin::NeedsHttps,
        PasskeyOrigin::NeedsHostname,
    ]
    .iter()
    .map(PasskeyOrigin::available)
    .collect();
    assert_eq!(
        available,
        ["yes", "use_localhost", "needs_https", "needs_hostname"]
    );
}
