use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::to_bytes;
use hub_folders::Folders;

use super::*;
use crate::SessionPlaces;
use crate::alone::Alone;
use crate::alone::projects::{LOCAL, copy, key_of};
use crate::projects::ProjectPlugins;
use crate::testing::NoSessions;

fn state_of(alone: &Alone) -> PluginsState {
    let settings = &alone.inner().settings;
    let folders = Folders::new(settings.db.clone(), None, |_, _| {});
    PluginsState {
        plugins: alone.plugins.clone(),
        project_plugins: ProjectPlugins::new(&alone.plugins, folders),
        places: std::sync::Arc::new(NoSessions),
        log: settings.log.clone(),
    }
}

async fn read(answer: Response) -> (u16, Value) {
    let status = answer.status().as_u16();
    let body = to_bytes(answer.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

#[tokio::test]
async fn what_a_refusal_says() {
    let alone = Alone::start_with(&[], |_| {}).await;
    let state = state_of(&alone);
    let names = ["jenkins", "jira"].map(str::to_string).to_vec();
    for (refused, status, code, message) in [
        (Refused::NotFound, 404, "NOT_FOUND", "Not found."),
        (
            Refused::Installed(names),
            409,
            "PLUGINS_INSTALLED",
            "Remove these plugins first: jenkins, jira",
        ),
        (
            Refused::Busy,
            409,
            "BUSY",
            "This marketplace is busy. Try again in a moment.",
        ),
        (
            Refused::AlreadyInstalled,
            409,
            "ALREADY_INSTALLED",
            "This plugin is already installed.",
        ),
        (
            Refused::SameName,
            409,
            "SAME_NAME",
            "Another plugin with this name is installed.",
        ),
        (
            Refused::CantInstall,
            409,
            "CANT_INSTALL",
            "This plugin can't be installed.",
        ),
        (
            Refused::NoAgents,
            409,
            "NO_AGENTS",
            "No agent can take this plugin.",
        ),
        (
            Refused::Removing,
            409,
            "PLUGIN_REMOVING",
            "This plugin is being removed.",
        ),
    ] {
        let (answered, body) = read(refusal(&state, refused)).await;
        let error = &body["error"];
        assert_eq!(answered, status, "{code}");
        assert_eq!(error["code"], code);
        assert_eq!(error["message"], message);
        let detail = (code == "PLUGINS_INSTALLED").then_some("jenkins, jira");
        assert_eq!(error["detail"], json!(detail));
    }
    assert_eq!(read(done(&state, Ok(()))).await, (204, Value::Null));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn bodies_that_are_refused() {
    let alone = Alone::start_with(&[], |_| {}).await;
    let state = || State(state_of(&alone));
    let auth = || {
        let id_hash = String::new();
        Some(Extension(Auth::Cookie { id_hash }))
    };
    let headers = HeaderMap::new;
    let agent = || Path(("jira".to_string(), "claude".to_string()));
    let mut answers = Vec::new();
    for body in ["[]", "{}", r#"{"marketplace":"x"}"#, r#"{"plugin":"x"}"#] {
        answers.push(install(state(), auth(), headers(), Ok(body.into())).await);
    }
    for body in ["[]", "{}", r#"{"on":"true"}"#, r#"{"on":1}"#] {
        answers.push(switch(state(), auth(), headers(), agent(), Ok(body.into())).await);
    }
    let id = Path("01M".to_string());
    answers.push(refresh_marketplace(state(), auth(), headers(), id, Ok("[]".into())).await);
    for answer in answers {
        let (status, body) = read(answer).await;
        assert_eq!(status, 400);
        assert_eq!(body["error"]["code"], "BAD_REQUEST");
    }
    assert!(alone.jobs().is_empty());
    alone.plugins.shutdown().await;
}

fn signed_in() -> Option<Extension<Auth>> {
    let id_hash = String::new();
    Some(Extension(Auth::Cookie { id_hash }))
}

async fn assert_says(alone: &Alone, refused: Refused, code: &str, message: &str) {
    let (status, body) = read(refusal(&state_of(alone), refused)).await;
    assert_eq!(status, 409, "{code}");
    assert_eq!(body["error"]["code"], code);
    assert_eq!(body["error"]["message"], message);
}

async fn assert_bad(answer: Response, sent: &str) {
    let (status, body) = read(answer).await;
    assert_eq!(status, 400, "{sent}");
    assert_eq!(body["error"]["code"], "BAD_REQUEST", "{sent}");
}

#[tokio::test]
async fn moves_that_are_refused() {
    let alone = Alone::start_with(&[], |_| {}).await;
    let why = "There is nothing to move.";
    assert_says(&alone, Refused::NothingToMove, "NOTHING_TO_MOVE", why).await;
    for sent in [
        "[]",
        r#"{"marketplace":"01M","plugin":"jira"}"#,
        r#"{"marketplace":"01M","agents":["a"]}"#,
        r#"{"plugin":"jira","agents":["a"]}"#,
        r#"{"marketplace":"01M","plugin":"jira","agents":"x"}"#,
        r#"{"marketplace":"01M","plugin":"jira","agents":["a",1]}"#,
        r#"{"marketplace":"01M","plugin":"jira","agents":null}"#,
    ] {
        let state = State(state_of(&alone));
        let answer = move_to_hub(state, signed_in(), HeaderMap::new(), Ok(sent.into()));
        assert_bad(answer.await, sent).await;
    }
    assert!(alone.jobs().is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn updates_and_retries_that_are_refused() {
    let alone = Alone::start_with(&[], |_| {}).await;
    let why = "There is no update for this plugin.";
    assert_says(&alone, Refused::NoUpdate, "NO_UPDATE", why).await;
    let gone = Refused::Unavailable("It is gone.".into());
    assert_says(&alone, gone, "UNAVAILABLE", "It is gone.").await;
    let state = || State(state_of(&alone));
    for sent in ["[]", "1", "{"] {
        let name = Path("jira".to_string());
        let answer = update(
            state(),
            signed_in(),
            HeaderMap::new(),
            name,
            Ok(sent.into()),
        );
        assert_bad(answer.await, sent).await;
    }
    let agent = Path(("jira".to_string(), "a".to_string()));
    let answer = settle(
        state(),
        signed_in(),
        HeaderMap::new(),
        agent,
        Ok("[]".into()),
    );
    assert_bad(answer.await, "[]").await;
    assert!(alone.jobs().is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn moves_out_of_a_project_that_are_refused() {
    let alone = Alone::start_with(&[], |_| {}).await;
    for sent in [
        r#"{"marketplace":"01M","plugin":"jira","agents":["a"],"project":1}"#,
        r#"{"marketplace":"01M","plugin":"jira","agents":["a"],"project":null}"#,
        r#"{"marketplace":"01M","plugin":"jira","agents":[],"project":"p"}"#,
        r#"{"marketplace":"01M","plugin":"jira","agents":["a","b"],"project":"p"}"#,
    ] {
        let state = State(state_of(&alone));
        let answer = move_to_hub(state, signed_in(), HeaderMap::new(), Ok(sent.into()));
        assert_bad(answer.await, sent).await;
    }
    assert!(alone.jobs().is_empty());
    alone.plugins.shutdown().await;
}

const KINDS: [&str; 3] = ["claude", "codex", "agy"];

fn state_in(alone: &Alone) -> State<PluginsState> {
    State(PluginsState {
        project_plugins: alone.projects.clone(),
        ..state_of(alone)
    })
}

#[tokio::test]
async fn settings_of_a_listed_project() {
    let (alone, _) = Alone::with_projects(&KINDS).await;
    let root = alone.new_repo("one");
    alone.work_in(&[&root]).await;
    let put = async |body: String| {
        let (state, headers) = (state_in(&alone), HeaderMap::new());
        set_in_listed(state, signed_in(), headers, Ok(body.into())).await
    };
    let body = |plugin: &str| {
        let project = key_of(&root);
        json!({ "project": project, "kind": "claude", "plugin": plugin, "on": false }).to_string()
    };
    let set = read(put(body("jira")).await).await;
    assert_eq!(set, (200, json!({ "set": false, "problems": [] })));
    let (status, refused) = read(put(body("none")).await).await;
    assert_eq!(
        (status, &refused["error"]["code"]),
        (404, &json!("NOT_FOUND"))
    );
    let (status, refused) = read(not_set(&state_in(&alone), NotSet::Removing)).await;
    let code = &refused["error"]["code"];
    assert_eq!((status, code), (409, &json!("PLUGIN_REMOVING")));
    for sent in [
        "",
        "[]",
        r#"{"kind":"claude","plugin":"jira","on":true}"#,
        r#"{"project":"x","plugin":"jira","on":true}"#,
        r#"{"project":"x","kind":"claude","on":true}"#,
        r#"{"project":"x","kind":"claude","plugin":"jira"}"#,
        r#"{"project":"x","kind":"claude","plugin":"jira","on":"true"}"#,
        r#"{"project":1,"kind":"claude","plugin":"jira","on":true}"#,
    ] {
        assert_bad(put(sent.to_string()).await, sent).await;
    }
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn asks_for_a_projects_own() {
    let (alone, _) = Alone::with_projects(&KINDS).await;
    let root = alone.new_repo("one");
    alone.work_in(&[&root]).await;
    let own = copy("other", "qa", true, &[LOCAL]);
    alone.fake.put_in_project("claude", &root, own);
    let ask = async |query: String| {
        let uri = format!("/x{query}").parse().unwrap();
        let (state, headers) = (state_in(&alone), HeaderMap::new());
        let (agent, query) = (Path("claude".to_string()), Query::try_from_uri(&uri));
        read(outside(state, signed_in(), headers, agent, query).await).await
    };
    let in_project = |key: &str| {
        let bytes = key.bytes().map(|byte| format!("%{byte:02X}"));
        format!("?project={}", bytes.collect::<String>())
    };
    let (status, listed) = ask(in_project(&key_of(&root))).await;
    assert_eq!(
        (status, &listed["plugins"][0]["name"]),
        (200, &json!("other"))
    );
    let none = json!({ "error": null, "plugins": [] });
    assert_eq!(ask(String::new()).await, (200, none));
    assert_eq!(ask(in_project("nobodys")).await.0, 404);
    alone.plugins.shutdown().await;
}

#[derive(Default)]
struct Running {
    cwd: PathBuf,
    started_with: Mutex<Option<BTreeMap<String, bool>>>,
}

#[async_trait]
impl SessionPlaces for Running {
    async fn place_of(&self, agent: &str) -> Result<(String, PathBuf), PlaceError> {
        Ok((agent.to_string(), self.cwd.clone()))
    }

    fn switches_of(&self, _agent: &str) -> Option<BTreeMap<String, bool>> {
        self.started_with.lock().unwrap().clone()
    }
}

struct InSession {
    alone: Alone,
    running: Arc<Running>,
}

impl InSession {
    async fn new() -> InSession {
        let (alone, _) = Alone::with_projects(&KINDS).await;
        let running = Arc::new(Running {
            cwd: alone.new_dir("work"),
            ..Running::default()
        });
        InSession { alone, running }
    }

    fn state(&self) -> State<PluginsState> {
        let State(state) = state_in(&self.alone);
        State(PluginsState {
            places: self.running.clone(),
            ..state
        })
    }

    async fn start(&self, agent: &str) -> BTreeMap<String, bool> {
        let projects = &self.alone.projects;
        let given = projects.for_launch(agent, &self.running.cwd).await.unwrap();
        let switches = given.map(|given| given.switches).unwrap_or_default();
        *self.running.started_with.lock().unwrap() = Some(switches.clone());
        switches
    }

    fn end(&self) {
        *self.running.started_with.lock().unwrap() = None;
    }

    async fn view(&self, agent: &str) -> Value {
        let agent = Path(agent.to_string());
        let answer = in_session(self.state(), signed_in(), HeaderMap::new(), agent);
        let (status, view) = read(answer.await).await;
        assert_eq!(status, 200);
        view
    }

    async fn needs_restart(&self) -> bool {
        self.view("claude").await["restart"].as_bool().unwrap()
    }

    async fn put(&self, plugin: &str, on: Value) -> bool {
        let path = Path(("claude".to_string(), plugin.to_string()));
        let body = json!({ "on": on }).to_string().into();
        let answer = set_in_project(self.state(), signed_in(), HeaderMap::new(), path, Ok(body));
        let (status, body) = read(answer.await).await;
        assert_eq!(status, 200);
        let restart = body["restart"].as_bool().unwrap();
        assert_eq!(body, json!({ "set": on, "restart": restart }));
        restart
    }
}

#[tokio::test]
async fn says_when_a_restart_is_needed() {
    let session = InSession::new().await;
    session.start("claude").await;
    assert!(!session.needs_restart().await);
    assert!(session.put("jira", json!(true)).await);
    assert!(session.needs_restart().await);
    assert!(!session.put("jira", Value::Null).await);
    assert!(!session.needs_restart().await);

    assert!(session.put("jira", json!(false)).await);
    session.end();
    assert!(!session.needs_restart().await);
    assert!(!session.put("wiki", json!(true)).await);
    let given = session.start("claude").await;
    assert!(!session.needs_restart().await);
    assert_eq!(json!(given), json!({ "jira": false, "wiki": true }));
    assert!(session.put("jira", json!(true)).await);
    assert!(!session.put("jira", json!(false)).await);
    session.alone.plugins.shutdown().await;
}

#[tokio::test]
async fn one_that_is_being_removed_is_off() {
    let session = InSession::new().await;
    let alone = &session.alone;
    let project = key_of(&session.running.cwd);
    for kind in ["claude", "agy"] {
        alone.switch_in_project(kind, &project, "Jira", true).await;
        alone.switch_in_project(kind, &project, "wiki", true).await;
    }
    session.start("claude").await;
    assert!(!session.needs_restart().await);
    alone.fake.fail("claude", "remove", "claude said no");
    assert!(alone.uninstall("jira").await.is_some());
    assert!(session.needs_restart().await);
    std::fs::remove_dir_all(alone.folders().join("off/jira")).unwrap();
    for agent in ["claude", "agy"] {
        let given = session.start(agent).await;
        assert_eq!(json!(given), json!({ "Jira": false, "wiki": true }));
        let shown = session.view(agent).await;
        assert_eq!(shown["restart"], false);
        let set = [("jira", false), ("wiki", true)];
        for (at, (name, on)) in set.into_iter().enumerate() {
            assert_eq!(shown["plugins"][at]["name"], name);
            assert_eq!(shown["plugins"][at]["set"], on, "{agent} {name}");
        }
    }
    assert!(alone.inner().switch_folders().has_off("Jira"));
    assert_eq!(alone.switched_in_projects().await.len(), 4);
    alone.plugins.shutdown().await;
}
