//! The checks every request to the core passes before routing.
//!
//! The core has no login, and listening on 127.0.0.1 is not enough: the same-origin policy stops
//! other web sites from reading responses, not from sending simple requests. A site that points
//! its own domain at this machine (DNS rebinding) is same-origin with the core, so unknown Host
//! names are refused. A page on another site always sends `Origin` with a non-GET request; the
//! CLI never does.

use url::{Host, Url};

/// `host[:port]` of `http://<value>`, lower-case, default port removed; `None` when it does not
/// parse.
fn authority(url: &Url) -> Option<String> {
    let host = url.host_str()?;
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    })
}

fn parse_host_header(host: &str) -> Option<Url> {
    Url::parse(&format!("http://{host}")).ok()
}

/// No Host header passes; otherwise it must be an IP address, `localhost`, this machine's name
/// or `<name>.local`. `hostname` is lower-case.
pub fn host_allowed(host: Option<&str>, hostname: &str) -> bool {
    let Some(host) = host else {
        return true;
    };
    let Some(url) = parse_host_header(host) else {
        return false;
    };
    match url.host() {
        Some(Host::Ipv4(_)) | Some(Host::Ipv6(_)) => true,
        Some(Host::Domain(name)) => {
            name == "localhost"
                || (!hostname.is_empty()
                    && (name == hostname || name == format!("{hostname}.local")))
        }
        None => false,
    }
}

/// A non-GET request with `Origin` passes only when the origin's `host[:port]` equals the Host
/// header's.
pub fn origin_allowed(method: &str, host: Option<&str>, origin: Option<&str>) -> bool {
    if method == "GET" {
        return true;
    }
    let Some(origin) = origin else {
        return true;
    };
    let Some(origin) = Url::parse(origin).ok().and_then(|u| authority(&u)) else {
        return false;
    };
    let Some(host) = host.and_then(parse_host_header).and_then(|u| authority(&u)) else {
        return false;
    };
    origin == host
}

/// Both checks; `false` means 403.
pub fn allowed(method: &str, host: Option<&str>, origin: Option<&str>, hostname: &str) -> bool {
    host_allowed(host, hostname) && origin_allowed(method, host, origin)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "my-box";

    #[test]
    fn hosts_allowed() {
        for host in [
            Some("127.0.0.1:7800"),
            Some("127.0.0.1"),
            Some("LOCALHOST:7800"),
            Some("[::1]:7800"),
            Some("127.1:7800"),
            Some("my-box"),
            Some("MY-BOX.local:7800"),
            None,
        ] {
            assert!(host_allowed(host, NAME), "{host:?}");
        }
    }

    #[test]
    fn hosts_forbidden() {
        for host in [
            "evil.example.com",
            "localhost.evil.com",
            "my-box.evil.com",
            "a b",
            "[::1",
        ] {
            assert!(!host_allowed(Some(host), NAME), "{host}");
        }
    }

    #[test]
    fn origins() {
        let host = Some("127.0.0.1:7801");
        let cases = [
            ("http://127.0.0.1:7801", true),
            ("HTTP://127.0.0.1:7801", true),
            ("http://evil.example.com", false),
            ("http://127.0.0.1:7802", false),
            ("null", false),
            ("not a url", false),
        ];
        for (origin, want) in cases {
            assert_eq!(origin_allowed("POST", host, Some(origin)), want, "{origin}");
        }
        assert!(origin_allowed(
            "POST",
            Some("127.0.0.1"),
            Some("http://127.0.0.1:80")
        ));
    }

    #[test]
    fn get_and_missing_origin_pass() {
        assert!(origin_allowed(
            "GET",
            Some("127.0.0.1:7801"),
            Some("http://evil.example.com")
        ));
        assert!(origin_allowed("POST", Some("127.0.0.1:7801"), None));
    }

    #[test]
    fn origin_without_host_header_is_forbidden() {
        assert!(!origin_allowed("POST", None, Some("http://127.0.0.1:7801")));
    }

    #[test]
    fn allowed_needs_both() {
        assert!(allowed("GET", Some("127.0.0.1:7801"), None, NAME));
        assert!(!allowed("GET", Some("evil.example.com"), None, NAME));
        assert!(!allowed(
            "POST",
            Some("127.0.0.1:7801"),
            Some("http://evil.example.com"),
            NAME
        ));
    }
}
