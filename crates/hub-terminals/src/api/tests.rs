use hub_base::store::open_partial;
use hub_base::testing::{START, part_env, wait_until};
use hub_base::{BaseHooks, Db};
use hub_folders::Folders;
use hub_platform::pty::{FakePtyHost, Program};

use super::*;
use crate::terminals::tests::{Hub, elsewhere};
use crate::testing::migrations;
use crate::{Deps, Hooks, assemble};

fn read(body: Value) -> Result<Change, String> {
    let read = read_change(body.as_object().unwrap());
    read.map_err(|refused| {
        assert_eq!(refused.status, StatusCode::BAD_REQUEST);
        refused.message
    })
}

#[test]
fn what_is_read_of_a_change() {
    let longest = "字".repeat(200);
    for (sent, name) in [(" dev ", "dev"), (&longest, &longest)] {
        let change = read(json!({ "name": sent }));
        assert!(matches!(change, Ok(Change::Name(read)) if read == *name));
    }
    for pinned in [true, false] {
        let change = read(json!({ "pinned": pinned }));
        assert!(matches!(change, Ok(Change::Pinned(read)) if read == pinned));
    }
    for name in ["  ".to_string(), "字".repeat(201)] {
        let refused = read(json!({ "name": name })).err().unwrap();
        assert_eq!(refused, "A name must be 1 to 200 characters.");
    }
    for body in [
        json!({}),
        json!({ "name": "x", "pinned": true }),
        json!({ "pinned": "yes" }),
        json!({ "shell": "cmd" }),
    ] {
        let refused = read(body).err().unwrap();
        let message = "Send either \"name\" or \"pinned\", which must be true or false.";
        assert_eq!(refused, message);
    }
}

#[test]
fn another_hub_is_given_its_launch() {
    let hub = Hub::new();
    let header = |made: (TerminalView, Option<Launch>)| {
        let r = launched(StatusCode::CREATED, made);
        assert_eq!(r.status(), StatusCode::CREATED);
        let header = r.headers().get("x-alweice-launch");
        header.map(|value| value.to_str().unwrap().to_string())
    };
    assert_eq!(header(hub.create_as(&Caller::Here).unwrap()), None);
    let made = hub.create_as(&elsewhere(None)).unwrap();
    let launch = made.1.as_ref().unwrap().as_str();
    let expected = format!("{}:{launch}", made.0.id);
    assert_eq!(header(made), Some(expected));
}

async fn started(dir: &std::path::Path, pty: &FakePtyHost) -> TerminalsState {
    let db = Db::new(open_partial(dir, &migrations()).unwrap());
    let (env, _) = part_env(dir, None, db.clone(), BaseHooks::default());
    let deps = Deps {
        pty: Arc::new(pty.clone()),
        folders: Folders::new(db, None, |_, _| {}),
    };
    let part = assemble(&env, deps, Hooks::default()).await;
    part.unwrap().state
}

async fn told(answer: Result<Response, Response>) -> (u16, Value) {
    let r = answer.unwrap_or_else(|refused| refused);
    let status = r.status().as_u16();
    let body = axum::body::to_bytes(r.into_body(), 64 * 1024).await;
    (
        status,
        serde_json::from_slice(&body.unwrap()).unwrap_or_default(),
    )
}

#[tokio::test]
async fn what_a_browser_asks_is_done() {
    let dir = tempfile::tempdir().unwrap();
    let pty = FakePtyHost::default();
    let state = started(dir.path(), &pty).await;
    let asked = || State(state.clone());
    let sent = |body: Value| Ok(Bytes::from(body.to_string()));
    let body = json!({ "shell": "cmd", "cwd": dir.path() });
    let (status, made) = told(create(asked(), Caller::Here, sent(body)).await).await;
    assert_eq!((status, &made["state"]), (201, &json!("running")));
    let id = || Path(made["id"].as_str().unwrap().to_string());

    let (status, changed) = told(change(asked(), id(), sent(json!({ "name": "dev" }))).await).await;
    assert_eq!((status, &changed["name"]), (200, &json!("dev")));
    let (status, changed) =
        told(change(asked(), id(), sent(json!({ "pinned": true }))).await).await;
    assert_eq!((status, &changed["pinnedAt"]), (200, &json!(START)));
    let taken = take_over(asked(), elsewhere(None), id(), sent(json!({}))).await;
    let (status, taken) = told(taken).await;
    assert_eq!(status, 200);
    assert_ne!(taken["owner"], "self");

    pty.opened()[0].exit();
    wait_until("the end", || !state.terminals.is_any_running());
    let again = start(asked(), Caller::Here, id(), sent(json!({}))).await;
    let (status, again) = told(again).await;
    assert_eq!((status, &again["owner"]), (200, &json!("self")));

    let shell = &pty.opened()[1];
    let name = "node.exe".to_string();
    shell.set_programs(vec![Program { pid: 7, name }]);
    for query in [None, Some("force=0"), Some("x=force=1")] {
        let query = RawQuery(query.map(str::to_string));
        let (status, refused) = told(remove(asked(), id(), query).await).await;
        assert_eq!(
            (status, &refused["error"]["code"]),
            (409, &json!("TERMINAL_BUSY"))
        );
    }
    assert_eq!(shell.ends(), 0);
    let force = RawQuery(Some("force=1".to_string()));
    assert_eq!(
        told(remove(asked(), id(), force).await).await,
        (204, Value::Null)
    );
    assert_eq!(shell.ends(), 1);
}
