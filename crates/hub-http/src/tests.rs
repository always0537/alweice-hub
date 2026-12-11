//! The proxy rule, with the same cases as `hub-client`'s release tests.

use super::{proxy_for, url_host};

#[test]
fn proxy_rules() {
    let p = Some("http://proxy:3128");
    assert_eq!(proxy_for("github.com", p, None).as_deref(), p);
    assert_eq!(proxy_for("github.com", None, None), None);
    assert_eq!(proxy_for("github.com", Some(" "), None), None);
    for host in ["127.0.0.1", "localhost", "::1"] {
        assert_eq!(proxy_for(host, p, None), None, "{host}");
    }
    assert_eq!(proxy_for("github.com", p, Some("*")), None);
    assert_eq!(
        proxy_for("github.com", p, Some("example.com, github.com")),
        None
    );
    assert_eq!(
        proxy_for(
            "objects.githubusercontent.com",
            p,
            Some(".githubusercontent.com")
        ),
        None
    );
    assert_eq!(
        proxy_for(
            "objects.githubusercontent.com",
            p,
            Some("githubusercontent.com")
        ),
        None
    );
    assert_eq!(
        proxy_for("notgithub.com", p, Some("github.com")).as_deref(),
        p
    );
}

#[test]
fn url_hosts() {
    assert_eq!(url_host("https://github.com/a/b"), "github.com");
    assert_eq!(url_host("http://127.0.0.1:8080/x"), "127.0.0.1");
    assert_eq!(url_host("https://user:pw@example.com:443/"), "example.com");
    assert_eq!(url_host("http://[::1]:7801/x"), "::1");
}
