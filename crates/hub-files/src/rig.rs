use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{Extension, Query, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::Response;
use hub_base::auth::Auth;
use hub_base::clock::ManualClock;
use hub_base::paths::PathRules;
use hub_base::testing::{App, part_env};
use hub_base::{BaseHooks, Db};
use rusqlite::Connection;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tempfile::TempDir;

use crate::download::encode_name;
use crate::trash::RealVolumes;
use crate::{Deps, Files, FilesState, Hooks, RemoteFiles, TrashSetup, store};

pub(crate) struct Rig {
    pub tmp: TempDir,
    pub clock: Arc<ManualClock>,
    pub state: FilesState,
}

fn folders() -> TempDir {
    let tmp = tempfile::tempdir().unwrap();
    for folder in ["data", "home"] {
        fs::create_dir(tmp.path().join(folder)).unwrap();
    }
    tmp
}

pub(crate) struct Answer {
    pub status: u16,
    pub headers: HeaderMap,
    pub bytes: Vec<u8>,
}

impl Rig {
    pub(crate) fn new() -> Rig {
        Rig::with_hooks(BaseHooks::default())
    }

    pub(crate) fn with_hooks(hooks: BaseHooks) -> Rig {
        Rig::over(folders(), hooks, None)
    }

    pub(crate) fn with_remote(remote: Arc<dyn RemoteFiles>) -> Rig {
        Rig::over(folders(), BaseHooks::default(), Some(remote))
    }

    pub(crate) fn app(&self) -> App {
        let routes = crate::routes().with_state(self.state.clone());
        App::new(
            routes,
            &self.state.auth,
            PathRules::new(crate::rules()),
            None,
        )
    }

    pub(crate) fn restarted(self) -> Rig {
        Rig::over(self.tmp, BaseHooks::default(), None)
    }

    fn over(tmp: TempDir, hooks: BaseHooks, remote: Option<Arc<dyn RemoteFiles>>) -> Rig {
        let (data_dir, home) = (tmp.path().join("data"), tmp.path().join("home"));
        let db = Db::new(store::open(&data_dir).unwrap());
        let (env, clock) = part_env(&data_dir, Some(home.clone()), db.clone(), hooks);
        let bus = env.bus.clone();
        let setup = TrashSetup {
            db,
            clock: clock.clone(),
            data_dir,
            home: Some(home),
            volumes: Arc::new(RealVolumes),
            publish: Arc::new(move |kind: &str, data: Value| {
                bus.publish(kind, None, data);
            }),
        };
        let files = Files::new(env.log.clone(), setup);
        let deps = remote.map_or_else(|| Deps::for_test(&env), |remote| Deps { remote });
        let state = FilesState::new(&env, deps, Hooks::default(), files);
        Rig { tmp, clock, state }
    }

    pub(crate) fn state(&self) -> State<FilesState> {
        State(self.state.clone())
    }

    pub(crate) fn home(&self) -> PathBuf {
        self.tmp.path().join("home")
    }

    pub(crate) fn data_dir(&self) -> PathBuf {
        self.tmp.path().join("data")
    }

    pub(crate) fn db(&self) -> Connection {
        store::open(&self.data_dir()).unwrap()
    }

    pub(crate) fn log(&self) -> String {
        fs::read_to_string(self.state.log.path()).unwrap_or_default()
    }

    pub(crate) fn normalized(&self, path: &Path) -> String {
        hub_platform::normalize_dir(&text(path), &self.home())
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    pub(crate) fn at(&self, name: &str) -> PathBuf {
        name.split('/')
            .fold(self.home(), |path, part| path.join(part))
    }

    pub(crate) fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.at(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    pub(crate) fn folder(&self, name: &str) -> PathBuf {
        let path = self.at(name);
        fs::create_dir_all(&path).unwrap();
        path
    }

    pub(crate) fn trashed_items(&self) -> i64 {
        self.db()
            .query_row("SELECT COUNT(*) FROM trash_items", [], |r| r.get(0))
            .unwrap()
    }

    pub(crate) fn in_trash(&self, id: &str) -> PathBuf {
        self.data_dir().join("trash").join("files").join(id)
    }
}

impl Answer {
    pub(crate) async fn of(response: Response) -> Answer {
        let (head, body) = response.into_parts();
        Answer {
            status: head.status.as_u16(),
            headers: head.headers,
            bytes: axum::body::to_bytes(body, usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        }
    }

    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }

    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(|value| value.to_str().unwrap())
    }

    #[track_caller]
    pub(crate) fn json(&self) -> Value {
        assert_eq!(self.status, 200, "{}", self.text());
        serde_json::from_slice(&self.bytes).unwrap()
    }

    #[track_caller]
    pub(crate) fn assert_error(&self, status: u16, code: &str) -> String {
        assert_eq!(self.status, status, "{}", self.text());
        let body: Value = serde_json::from_slice(&self.bytes).unwrap();
        assert_eq!(body["error"]["code"], code, "{body}");
        body["error"]["message"].as_str().unwrap().to_string()
    }
}

pub(crate) fn browser() -> Option<Extension<Auth>> {
    let id_hash = "a-browser".to_string();
    Some(Extension(Auth::Cookie { id_hash }))
}

pub(crate) fn body(body: &Value) -> Result<Bytes, BytesRejection> {
    Ok(body.to_string().into())
}

pub(crate) fn query<T: DeserializeOwned>(
    pairs: &[(&str, &str)],
) -> Result<Query<T>, QueryRejection> {
    let pairs: Vec<String> = pairs
        .iter()
        .map(|(key, value)| format!("{key}={}", encode_name(value)))
        .collect();
    Query::try_from_uri(&format!("/?{}", pairs.join("&")).parse().unwrap())
}

pub(crate) fn upload_headers(len: usize) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        hub_base::guard::UPLOAD_HEADER,
        HeaderValue::from_static("1"),
    );
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    headers
}

pub(crate) fn stalled_after(bytes: impl Into<Bytes>) -> Body {
    use futures_util::StreamExt;
    let sent = futures_util::stream::iter([Ok::<_, std::io::Error>(bytes.into())]);
    Body::from_stream(sent.chain(futures_util::stream::pending()))
}

pub(crate) fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub(crate) fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .unwrap()
        .map(|item| item.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

pub(crate) fn mtime_of(path: &Path) -> i64 {
    crate::millis(fs::symlink_metadata(path).unwrap().modified())
}

pub(crate) async fn eventually(mut check: impl FnMut() -> bool) {
    for _ in 0..1000 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never happened");
}

/// `false` where Windows does not let this user make one.
pub(crate) fn link(target: &Path, at: &Path) -> bool {
    match hub_platform::make_link(&text(target), at) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::Unsupported => false,
        Err(e) => panic!("{e}"),
    }
}
