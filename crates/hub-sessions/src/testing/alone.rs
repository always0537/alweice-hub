use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::http::{HeaderMap, Request};
use hub_agent::adapters;
use hub_agent_base::Kinds;
use hub_agent_base::registry::{self, NewAgent, Record};
use hub_base::auth::Auth;
use hub_base::clock::ManualClock;
use hub_base::testing::part_env;
use hub_base::{BaseHooks, Db};
use rusqlite::Connection;
use serde_json::Value;
use tower::ServiceExt;

use crate::{Deps, Hooks, SessionsState, store};

pub(crate) struct Alone {
    _dir: tempfile::TempDir,
    root: PathBuf,
    router: Router,
    pub(crate) state: SessionsState,
    pub(crate) clock: Arc<ManualClock>,
}

pub(crate) struct Answer {
    pub(crate) status: u16,
    pub(crate) headers: HeaderMap,
    pub(crate) bytes: Bytes,
}

impl Answer {
    pub(crate) fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes).unwrap_or_else(|e| panic!("{e}: {}", self.text()))
    }

    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }

    pub(crate) fn error(&self) -> (u16, String) {
        let code = self.json()["error"]["code"].take();
        (self.status, code.as_str().unwrap_or_default().to_string())
    }

    pub(crate) fn all(&self, name: &str) -> Vec<&str> {
        let values = self.headers.get_all(name).iter();
        values.map(|value| value.to_str().unwrap()).collect()
    }
}

impl Alone {
    pub(crate) async fn start() -> Alone {
        let dir = tempfile::tempdir().unwrap();
        let root = spelled_as_the_system_does(dir.path());
        let (data, home) = (root.join("data"), root.join("home"));
        fs::create_dir(&data).unwrap();
        fs::create_dir(&home).unwrap();
        let db = Db::new(store::open(&data).unwrap());
        let (env, clock) = part_env(&data, Some(home), db, BaseHooks::default());
        let deps = Deps {
            kinds: Kinds::new(adapters::ALL),
            ..Deps::for_test(&env).await
        };
        let part = crate::assemble(&env, deps, Hooks::default()).await.unwrap();
        (part.stop)().await;
        Alone {
            _dir: dir,
            root,
            router: part.router,
            state: part.state,
            clock,
        }
    }

    pub(crate) fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    pub(crate) fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    pub(crate) fn conn(&self) -> Connection {
        store::open(&self.data()).unwrap()
    }

    pub(crate) fn log(&self) -> String {
        fs::read_to_string(self.state.log.path()).unwrap_or_default()
    }

    pub(crate) fn folder(&self, name: &str) -> PathBuf {
        let dir = self.home().join(name);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub(crate) fn add_agent(&self, kind: &str, dir: Option<&Path>, name: &str) -> Record {
        let env = self.state.agent_env.as_ref().unwrap();
        let dir = dir.map(|dir| dir.to_str().unwrap());
        let new = NewAgent { kind, dir, name };
        let prepared = registry::prepare(env, new, &self.state.kinds).unwrap();
        registry::insert(&mut self.conn(), &prepared).unwrap()
    }

    pub(crate) fn add_agent_of_an_unknown_kind(&self, name: &str) {
        let sql = "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
                   VALUES ('gone1', 'gone', NULL, '', ?1, ?1)";
        self.conn().execute(sql, [name]).unwrap();
    }

    pub(crate) async fn ask(&self, method: &str, path: &str, body: impl Into<Body>) -> Answer {
        self.send(Request::builder().method(method).uri(path), body)
            .await
    }

    pub(crate) async fn send(
        &self,
        request: axum::http::request::Builder,
        body: impl Into<Body>,
    ) -> Answer {
        let signed_in = Auth::Cookie {
            id_hash: String::new(),
        };
        let request = request.extension(signed_in).body(body.into()).unwrap();
        let answer = self.router.clone().oneshot(request).await.unwrap();
        let (parts, body) = answer.into_parts();
        Answer {
            status: parts.status.as_u16(),
            headers: parts.headers,
            bytes: to_bytes(body, usize::MAX).await.unwrap(),
        }
    }
}

fn spelled_as_the_system_does(dir: &Path) -> PathBuf {
    let real = fs::canonicalize(dir).unwrap();
    hub_platform::normalize_dir(&real.to_string_lossy(), Path::new("")).unwrap()
}

pub(crate) fn link(target: &Path, at: &Path) -> bool {
    match hub_platform::make_link(&target.to_string_lossy(), at) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {
            eprintln!("skipped: no right to make links here");
            false
        }
        Err(e) => panic!("{e}"),
    }
}
