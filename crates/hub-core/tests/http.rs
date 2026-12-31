mod common;

use common::{JSON, TestCore};

const INDEX: &str = "<!doctype html><div id=\"app\"></div>";

fn core() -> TestCore {
    TestCore::start(&[("index.html", INDEX), ("assets/app.js", "console.log(1)")])
}

#[test]
fn every_response_has_the_csp() {
    let c = core();
    let csp = "default-src 'self'; img-src 'self' https: data: blob:; frame-ancestors 'none'";
    let host = format!("evil.example:{}", c.port);
    for r in [
        c.get("/api/auth/state"),
        c.get("/"),
        c.get("/api/nope"),
        c.req("GET", "/", &[("Host", &host)], None),
        c.req("OPTIONS", "/", &[], None),
        c.req("POST", "/api/x", &[], None),
    ] {
        assert_eq!(r.all("content-security-policy"), vec![csp], "{}", r.status);
        assert!(r.header("access-control-allow-origin").is_none());
    }
}

fn login(c: &TestCore, host: Option<&str>, origin: &str, password: &str) -> common::Resp {
    let body = format!(r#"{{"password": "{password}"}}"#);
    let mut headers = vec![JSON, ("Origin", origin)];
    if let Some(h) = host {
        headers.push(("Host", h));
    }
    c.req("POST", "/api/auth/login", &headers, Some(&body))
}

#[test]
fn with_proxy_origins_only_those_names_pass() {
    let mut c = core();
    c.proxy_origins =
        vec![hub_core::config::ProxyOrigin::parse("https://MyPC.example.ts.net").unwrap()];
    c.restart();
    c.set_password("right horse battery");
    let name = "mypc.example.ts.net";
    let own = "https://mypc.example.ts.net";

    let r = c.req("GET", "/api/auth/state", &[("Host", name)], None);
    assert_eq!(r.status, 200);
    let r = login(&c, Some(name), own, "right horse battery");
    assert_eq!(r.status, 204, "{}", r.body);
    assert!(r.header("set-cookie").is_some());

    for host in [
        "evil.example",
        "mypc.example.ts.net.evil.example",
        "x.mypc.example.ts.net",
        "evilmypc.example.ts.net",
    ] {
        let r = c.req("GET", "/api/auth/state", &[("Host", host)], None);
        assert_eq!(r.status, 421, "{host}");
        assert_eq!(r.code(), "BAD_HOST", "{host}");
    }
    for origin in [
        "https://evil.example",
        "https://mypc.example.ts.net.evil.example",
        "http://mypc.example.ts.net",
        "https://mypc.example.ts.net:8443",
    ] {
        let r = login(&c, Some(name), origin, "right horse battery");
        assert_eq!(r.status, 403, "{origin}");
        assert_eq!(r.code(), "CROSS_SITE", "{origin}");
    }
    assert_eq!(c.get("/api/auth/state").status, 200);
}
