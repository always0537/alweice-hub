use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use hub_agent::adapters;
use hub_agent_base::Kinds;
use hub_agent_base::registry::{self, NewAgent, Record};
use hub_base::auth::{VIA_BROWSER, VIA_HEADER};
use hub_base::clock::ManualClock;
use hub_base::paths::PathRules;
use hub_base::testing::{App, JSON, Resp, part_env};
use hub_base::{BaseHooks, Db};
use hub_folders::testing::as_git_spells;
use rusqlite::Connection;

use crate::{Deps, Hooks, SessionsState, store};

pub(crate) struct Alone {
    _dir: tempfile::TempDir,
    root: PathBuf,
    pub(crate) app: App,
    pub(crate) state: SessionsState,
    pub(crate) clock: Arc<ManualClock>,
}

impl Alone {
    pub(crate) async fn start() -> Alone {
        let dir = tempfile::tempdir().unwrap();
        let root = as_git_spells(dir.path());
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
        let app = App::new(part.router, &env.auth, PathRules::new(crate::rules()), None);
        Alone {
            _dir: dir,
            root,
            app,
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

    pub(crate) async fn ask(&self, method: &str, path: &str, body: impl Into<Body>) -> Resp {
        self.send(method, path, &[JSON], body).await
    }

    pub(crate) async fn send(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: impl Into<Body>,
    ) -> Resp {
        let bearer = self.app.bearer();
        let signed_in = [("authorization", &*bearer), (VIA_HEADER, VIA_BROWSER)];
        let headers = [&signed_in, headers].concat();
        self.app.req(method, path, &headers, body).await
    }
}
