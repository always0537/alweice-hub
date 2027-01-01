use axum::routing::any;
use serde_json::{Value, json};

use super::*;
use crate::lock::LOCK_PATH;
use crate::paths::{PathMatch, PathRule};
use crate::rig::Rig;
use crate::testing::{App, JSON, Resp};

const HERE: &str = "/api/pictures/p1/view";
const THERE: &str = "/api/machines/m1/api/pictures/p1/view";

struct Pictures {
    rig: Rig,
    app: App,
}

impl Pictures {
    fn new() -> Pictures {
        let rig = Rig::new();
        let rules = PathRules::new(vec![PathRule {
            view_pass: true,
            ..PathRule::new(PathMatch::Segments(&["api", "pictures", "*", "view"]))
        }]);
        let routes = Router::new().route("/api/{*rest}", any(async || "routed"));
        let app = App::new(routes, &rig.auth, rules, None);
        Pictures { rig, app }
    }

    async fn ask(&self, headers: &[(&str, &str)], body: Value) -> Resp {
        let headers = [headers, &[JSON]].concat();
        self.app
            .req("POST", VIEW_PASS_PATH, &headers, body.to_string())
            .await
    }

    async fn pass(&self, cookie: &str, path: &str) -> String {
        let r = self
            .ask(&[("Cookie", cookie)], json!({ "path": path }))
            .await;
        assert_eq!(r.status, 200, "{}", r.body);
        let answer = r.json();
        assert_eq!(answer["expiresIn"], 120);
        assert_eq!(answer.as_object().unwrap().len(), 2, "{answer}");
        answer["pass"].as_str().unwrap().to_string()
    }

    fn now(&self) -> i64 {
        self.rig.auth.config.clock.now()
    }
}

#[tokio::test]
async fn a_pass_is_given_for_a_picture() {
    let pictures = Pictures::new();
    let cookie = pictures.app.sign_in().await;
    for path in [HERE, THERE] {
        let first = pictures.pass(&cookie, path).await;
        let second = pictures.pass(&cookie, path).await;
        assert_ne!(first, second);
        for pass in [first, second] {
            assert_eq!(pass.len(), 32, "{pass}");
            assert!(
                pass.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "{pass}"
            );
            let passes = &pictures.rig.auth.view_passes;
            assert!(passes.sign_in_for(&pass, path, pictures.now()).is_some());
        }
    }
}

#[tokio::test]
async fn other_paths_get_no_pass() {
    let pictures = Pictures::new();
    let cookie = pictures.app.sign_in().await;
    for path in [
        "/api/pictures/p1/view?t=1",
        "/api/pictures/p1?x/view",
        "/api/sessions",
        "/api/pictures/p1",
        "/api/machines/m1/api/sessions",
        "/api/machines//api/pictures/p1/view",
    ] {
        let r = pictures
            .ask(&[("Cookie", &cookie)], json!({ "path": path }))
            .await;
        assert_eq!(r.status, 400, "{path}");
        assert_eq!(r.code(), "BAD_REQUEST", "{path}");
        assert_eq!(
            r.json()["error"]["message"],
            "This path does not take a pass.",
            "{path}"
        );
    }
    for body in [json!({}), json!({ "path": 5 }), json!([HERE])] {
        let r = pictures.ask(&[("Cookie", &cookie)], body.clone()).await;
        assert_eq!(r.status, 400, "{body}");
        assert_eq!(r.code(), "BAD_REQUEST", "{body}");
    }
}

#[tokio::test]
async fn only_a_signed_in_browser_gets_a_pass() {
    let pictures = Pictures::new();
    let body = json!({ "path": HERE });
    let r = pictures.ask(&[], body.clone()).await;
    assert_eq!((r.status, r.code().as_str()), (401, "UNAUTHORIZED"));

    let bearer = pictures.app.bearer();
    let token = ("Authorization", bearer.as_str());
    for headers in [vec![token], vec![token, ("X-Alweice-Via", "browser")]] {
        let r = pictures.ask(&headers, body.clone()).await;
        assert_eq!((r.status, r.code().as_str()), (403, "BROWSER_ONLY"));
    }

    let cookie = pictures.app.sign_in().await;
    let r = pictures.app.as_browser("POST", LOCK_PATH, &cookie).await;
    assert_eq!(r.status, 204);
    let r = pictures.ask(&[("Cookie", &cookie)], body).await;
    assert_eq!((r.status, r.code().as_str()), (423, "LOCKED"));
}
