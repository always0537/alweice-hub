use axum::body::to_bytes;
use axum::http::{HeaderValue, Method};
use hub_base::auth::{VIA_BROWSER, VIA_HEADER};
use hub_base::lock::allowed_while_locked;
use hub_folders::Folders;

use super::*;
use crate::alone::Alone;
use crate::projects::ProjectPlugins;
use crate::testing::{NoSessions, offering, row};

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
#[tokio::test]
async fn switches_that_are_refused() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let names = ["jira", "wiki", "away"];
    let files = names.map(|name| format!("{name}/SKILL.md"));
    let files = files.each_ref().map(|path| (&**path, "x"));
    let id = alone.add("qa", &offering("qa", &names), &files).await;
    assert_eq!(alone.take(&id, "jira").await, None);
    assert_eq!(alone.take(&id, "wiki").await, None);
    alone.fake.fail("claude", "remove", "no");
    assert!(alone.uninstall("wiki").await.is_some());
    let state = || State(state_of(&alone));
    let cookie = || {
        let id_hash = String::new();
        Some(Auth::Cookie { id_hash })
    };
    let of_marketplace = async |id: &str, auth: Option<Auth>, headers, body: &'static str| {
        let (auth, body) = (auth.map(Extension), Ok(body.into()));
        read(set_marketplace_auto(state(), auth, headers, Path(id.into()), body).await).await
    };
    let of_plugin = async |name: &str, auth: Option<Auth>, headers, body: &'static str| {
        let (auth, body) = (auth.map(Extension), Ok(body.into()));
        read(set_plugin_auto(state(), auth, headers, Path(name.into()), body).await).await
    };
    let none = HeaderMap::new;
    let off = r#"{"on":false}"#;
    let mut answers = Vec::new();
    for body in [r#"{"on":"x"}"#, r#"{"on":null}"#, "{}", "[]", "1", "x"] {
        for answer in [
            of_marketplace(&id, cookie(), none(), body).await,
            of_plugin("jira", cookie(), none(), body).await,
        ] {
            answers.push((answer, 400, "BAD_REQUEST"));
        }
    }
    let gone = of_marketplace("01NONE", cookie(), none(), off).await;
    answers.push((gone, 404, "NOT_FOUND"));
    for name in ["none", "away"] {
        let gone = of_plugin(name, cookie(), none(), off).await;
        answers.push((gone, 404, "NOT_FOUND"));
    }
    let removing = of_plugin("wiki", cookie(), none(), off).await;
    answers.push((removing, 409, "PLUGIN_REMOVING"));
    for auth in [None, Some(Auth::Bearer)] {
        for answer in [
            of_marketplace(&id, auth.clone(), none(), off).await,
            of_plugin("jira", auth.clone(), none(), off).await,
        ] {
            answers.push((answer, 403, "BROWSER_ONLY"));
        }
    }
    for ((status, body), expected, code) in answers {
        assert_eq!((status, &body["error"]["code"]), (expected, &json!(code)));
    }
    for path in [
        format!("/api/plugins/marketplaces/{id}/auto-update"),
        "/api/plugins/installed/jira/auto-update".to_string(),
    ] {
        assert!(!allowed_while_locked(&Method::PUT, &path), "{path}");
    }
    let switches = async || {
        let listed = alone.list().await;
        let of_plugin = row(&listed, "jira")["autoUpdate"].clone();
        [listed["marketplaces"][0]["autoUpdate"].clone(), of_plugin]
    };
    assert_eq!(switches().await, [true, true]);
    let rows = "SELECT count(*) FROM plugin_auto";
    let rows = alone.db(|c| c.query_row(rows, [], |r| r.get::<_, i64>(0)));
    assert_eq!(rows.await, 0);

    let via = || {
        HeaderMap::from_iter([(
            VIA_HEADER.parse().unwrap(),
            HeaderValue::from_static(VIA_BROWSER),
        )])
    };
    let bearer = || Some(Auth::Bearer);
    let done = (204, Value::Null);
    assert_eq!(of_marketplace(&id, bearer(), via(), off).await, done);
    assert_eq!(of_plugin("jira", bearer(), via(), off).await, done);
    assert_eq!(switches().await, [false, false]);
    alone.plugins.shutdown().await;
}
