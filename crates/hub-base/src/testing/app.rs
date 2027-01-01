use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use serde_json::json;
use tower::ServiceExt;

use super::{JSON, PASSWORD, Resp};
use crate::paths::PathRules;
use crate::web::layers;
use crate::{AuthState, auth, lock, view_pass};

#[derive(Clone)]
pub struct App {
    router: Router,
    pub port: u16,
    token: String,
}

impl App {
    pub fn new(routes: Router, auth: &AuthState, rules: PathRules, web: Option<Router>) -> App {
        let routes = routes
            .merge(auth::routes(auth.clone()))
            .merge(lock::routes(auth.clone()))
            .merge(view_pass::routes(auth.clone(), rules.clone()));
        App {
            router: layers(routes, auth.clone(), rules, false, web),
            port: auth.port,
            token: auth.config.token.clone(),
        }
    }

    pub fn bearer(&self) -> String {
        format!("Bearer {}", self.token)
    }

    pub async fn req(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: impl Into<Body>,
    ) -> Resp {
        let mut request = Request::builder().method(method).uri(path);
        if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
            request = request.header(header::HOST, format!("127.0.0.1:{}", self.port));
        }
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request.body(body.into()).unwrap();
        Resp::of(self.router.clone().oneshot(request).await.unwrap()).await
    }

    pub async fn get(&self, path: &str) -> Resp {
        self.req("GET", path, &[], Body::empty()).await
    }

    pub async fn as_browser(&self, method: &str, path: &str, cookie: &str) -> Resp {
        if method == "GET" {
            return self
                .req(method, path, &[("Cookie", cookie)], Body::empty())
                .await;
        }
        self.req(method, path, &[("Cookie", cookie), JSON], "{}")
            .await
    }

    pub async fn login(&self, password: &str) -> Resp {
        let body = json!({ "password": password }).to_string();
        self.req("POST", auth::LOGIN_PATH, &[JSON], body).await
    }

    pub async fn sign_in(&self) -> String {
        let r = self.login(PASSWORD).await;
        assert_eq!(r.status, 204, "{}", r.body);
        r.cookie()
    }
}
