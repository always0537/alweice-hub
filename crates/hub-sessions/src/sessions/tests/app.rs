use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use hub_base::paths::PathRules;
use hub_base::testing::{PASSWORD, Resp, part_env};
use hub_base::{AuthState, BaseHooks, Db, auth, web};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::team::Rig;
use crate::agent_mcp::AgentMcp;
use crate::sessions::LAUNCH_HEADER;
use crate::sign_ins::{KEEP, LIMIT, Settings, SignIns};
use crate::{Deps, SessionsState};

const PORT: u16 = 7801;
const TOKEN: &str = "test-token-0123456789";
const ORIGIN: &str = "http://127.0.0.1:7801";

#[derive(Clone, Copy)]
pub(crate) enum By<'a> {
    Nobody,
    Page(&'a str),
    Token(Option<&'a str>),
}

pub(crate) const TOKEN_ALONE: By = By::Token(None);

pub(crate) struct App(Router);

impl Rig {
    pub(crate) async fn app(&self) -> App {
        let db = Db::new(self.fx.conn());
        let home = Some(self.fx.home.clone());
        let hooks = BaseHooks::default();
        let (mut env, _) = part_env(&self.fx.data, home, db, hooks);
        env.config.token = TOKEN.to_string();
        env.config.clock = self.fx.clock.clone();
        let (config, log) = (env.config.clone(), env.log.clone());
        let auth = AuthState::new(PORT, config, env.db.clone(), log, env.hooks.clone());
        let deps = Deps::for_test(&env).await;
        let version = env.hooks.version().to_string();
        let agent_mcp = AgentMcp::new(
            self.fx.data.clone(),
            PORT,
            version,
            env.log.clone(),
            Vec::new(),
        );
        let settings = Settings {
            limit: LIMIT,
            keep: KEEP,
            on_success: Arc::new(|_| {}),
        };
        let state = SessionsState {
            sessions: self.sessions.clone(),
            agent_mcp: Arc::new(agent_mcp),
            sign_ins: SignIns::new(env.log.clone(), settings),
            variables: Arc::default(),
            log: env.log,
            config: env.config,
            db: env.db,
            clock: self.fx.clock.clone(),
            auth: auth.clone(),
            files: deps.files,
            kinds: deps.kinds,
            agent_env: deps.agent_env,
        };
        let routes = crate::routes().with_state(state);
        let routes = routes.merge(auth::routes(auth.clone()));
        let rules = PathRules::new(crate::rules());
        App(web::layers(routes, auth, rules, false, None))
    }

    pub(crate) async fn sign_in(&self, app: &App) -> String {
        auth::set_password(&mut self.fx.conn(), PASSWORD).unwrap();
        let headers = [("Origin", ORIGIN), hub_base::testing::JSON];
        let body = json!({ "password": PASSWORD });
        let r = app.send("POST", auth::LOGIN_PATH, &headers, Some(&body));
        let r = r.await;
        assert_eq!(r.status, 204, "{}", r.body);
        let cookie = r.header("set-cookie").unwrap();
        cookie.split(';').next().unwrap().to_string()
    }
}

impl App {
    pub(crate) async fn send(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Resp {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, format!("127.0.0.1:{PORT}"));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let body = body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
        let answer = self.0.clone().oneshot(request.body(body).unwrap()).await;
        let (parts, body) = answer.unwrap().into_parts();
        let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        let headers = parts.headers.iter();
        Resp {
            status: parts.status.as_u16(),
            headers: headers
                .map(|(name, value)| (name.to_string(), value.to_str().unwrap().to_string()))
                .collect(),
            body: String::from_utf8_lossy(&bytes).into_owned(),
            bytes: bytes.to_vec(),
        }
    }

    pub(crate) async fn ask(
        &self,
        by: By<'_>,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Resp {
        let bearer = format!("Bearer {TOKEN}");
        let mut headers = vec![hub_base::testing::JSON];
        match by {
            By::Nobody => {}
            By::Page(cookie) => headers.extend([("Cookie", cookie), ("Origin", ORIGIN)]),
            By::Token(launch) => {
                headers.push(("Authorization", &bearer));
                headers.extend(launch.map(|launch| (LAUNCH_HEADER, launch)));
            }
        }
        self.send(method, path, &headers, body).await
    }
}

pub(crate) fn launch_of(r: &Resp) -> Option<(&str, &str)> {
    r.header(LAUNCH_HEADER)?.split_once(':')
}

pub(crate) fn bearer() -> String {
    format!("Bearer {TOKEN}")
}
