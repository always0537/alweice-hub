use std::path::Path;
use std::sync::Arc;

use axum::Router;
use axum::routing::get;
use rusqlite::Connection;
use tempfile::TempDir;

use crate::clock::ManualClock;
use crate::paths::PathRules;
use crate::store::{MIGRATIONS, open_partial};
use crate::testing::{App, PASSWORD, part_env};
use crate::{AuthState, BaseHooks, Db, auth};

pub(crate) const PROBE: &str = "/api/probe";

pub(crate) struct Rig {
    dir: TempDir,
    pub clock: Arc<ManualClock>,
    pub auth: AuthState,
    pub app: App,
}

impl Rig {
    pub(crate) fn new() -> Rig {
        let rig = Rig::over(tempfile::tempdir().unwrap());
        auth::set_password(&mut rig.db(), PASSWORD).unwrap();
        rig
    }

    pub(crate) fn restarted(self) -> Rig {
        Rig::over(self.dir)
    }

    fn over(dir: TempDir) -> Rig {
        let db = Db::new(open(dir.path()));
        let (env, clock) = part_env(dir.path(), None, db, BaseHooks::default());
        let routes = Router::new()
            .route(PROBE, get(|| async { "probe" }))
            .route("/api/events", get(|| async { "events" }))
            .route("/mcp", get(|| async { "mcp" }).post(|| async { "mcp" }));
        let web = Router::new().fallback(|| async { "web" });
        let app = App::new(routes, &env.auth, PathRules::new(Vec::new()), Some(web));
        Rig {
            dir,
            clock,
            auth: env.auth,
            app,
        }
    }

    pub(crate) fn dir(&self) -> &Path {
        self.dir.path()
    }

    pub(crate) fn db(&self) -> Connection {
        open(self.dir.path())
    }

    pub(crate) fn sign_ins(&self) -> i64 {
        self.db()
            .query_row("SELECT COUNT(*) FROM login_sessions", [], |r| r.get(0))
            .unwrap()
    }
}

fn open(data_dir: &Path) -> Connection {
    open_partial(data_dir, MIGRATIONS).unwrap()
}
