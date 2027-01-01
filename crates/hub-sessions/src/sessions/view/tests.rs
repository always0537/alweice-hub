use axum::http::StatusCode;
use serde_json::json;

use crate::sessions::tests::{Fixture, S1, S2, S3, START};
use crate::sessions::{SessionError, SessionView};

#[test]
fn live_errors_have_their_codes_and_messages() {
    let cases = [
        (
            SessionError::TaskNotStoppable,
            409,
            "TASK_NOT_STOPPABLE",
            "This work can't be stopped.",
        ),
        (
            SessionError::SessionEnded,
            409,
            "SESSION_ENDED",
            "This session has ended.",
        ),
        (
            SessionError::AlreadyAnswered,
            409,
            "ALREADY_ANSWERED",
            "Already answered.",
        ),
        (
            SessionError::BadAnswer,
            400,
            "BAD_ANSWER",
            "That answer isn't one of the options.",
        ),
        (
            SessionError::UnknownModel,
            400,
            "UNKNOWN_MODEL",
            "Unknown model.",
        ),
        (
            SessionError::NoSuchModel {
                asked: "x".into(),
                known: vec!["Default".into(), "Fast".into()],
            },
            400,
            "UNKNOWN_MODEL",
            "Unknown model \"x\". This agent has: Default, Fast.",
        ),
        (
            SessionError::NoSuchModel {
                asked: "x".into(),
                known: Vec::new(),
            },
            400,
            "UNKNOWN_MODEL",
            "Unknown model \"x\". This agent has no models to choose from.",
        ),
        (
            SessionError::UnknownMode,
            400,
            "UNKNOWN_MODE",
            "Unknown mode.",
        ),
        (
            SessionError::UnknownEffort,
            400,
            "UNKNOWN_EFFORT",
            "Unknown effort.",
        ),
        (
            SessionError::ShuttingDown,
            503,
            "SHUTTING_DOWN",
            "Alweice Hub is shutting down.",
        ),
        (
            SessionError::EmptyPrompt,
            400,
            "EMPTY_PROMPT",
            "Type a message first.",
        ),
        (
            SessionError::AgentStartFailed("No reply within 30 seconds.".into()),
            424,
            "AGENT_START_FAILED",
            "No reply within 30 seconds.",
        ),
        (
            SessionError::AgentRejected("no reply to set_model within 8s".into()),
            424,
            "AGENT_REJECTED",
            "no reply to set_model within 8s",
        ),
        (
            SessionError::AgentError("no reply to interrupt within 8s".into()),
            424,
            "AGENT_ERROR",
            "no reply to interrupt within 8s",
        ),
        (
            SessionError::ResumeCwdNotFound("D:\\gone".into()),
            409,
            "CWD_NOT_FOUND",
            "D:\\gone doesn't exist or isn't a folder.",
        ),
        (
            SessionError::RequestNotFound,
            404,
            "REQUEST_NOT_FOUND",
            "Request not found.",
        ),
    ];
    for (err, status, code, message) in cases {
        assert_eq!(
            err.status(),
            StatusCode::from_u16(status).unwrap(),
            "{err:?}"
        );
        assert_eq!(err.code(), code, "{err:?}");
        assert_eq!(err.to_string(), message, "{err:?}");
    }
}

fn find<'a>(views: &'a [SessionView], id: &str) -> &'a SessionView {
    views.iter().find(|v| v.id == id).unwrap()
}

#[tokio::test]
async fn views_of_ended_sessions() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "ok", START);
    fx.add_row("01B", &fx.off, S2, "off", START);
    let sessions = fx.open();
    let (views, _) = sessions.list().await.unwrap();

    let ok = serde_json::to_value(find(&views, "01A")).unwrap();
    assert_eq!(ok["state"], "ended");
    assert_eq!(ok["exitReason"], json!(null));
    assert_eq!(ok["resumable"], json!({"ok": true, "reason": null}));
    assert_eq!(ok["agentStatus"], "ok");
    assert_eq!(ok["agentHint"], json!(null));

    let hint = fx.hint(&fx.off);
    let off = serde_json::to_value(find(&views, "01B")).unwrap();
    assert_eq!(off["state"], "ended");
    assert_eq!(off["agentStatus"], "not_signed_in");
    assert_eq!(off["agentHint"], json!(hint));
    assert_eq!(off["resumable"], json!({"ok": false, "reason": hint}));

    let gone = fx.work.join("gone");
    std::fs::create_dir_all(&gone).unwrap();
    let gone_str = gone.to_string_lossy().into_owned();
    fx.conn()
        .execute(
            "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
             VALUES ('01C', ?1, ?2, ?3, 'gone', ?4)",
            rusqlite::params![fx.ok.id, S3, gone_str, START],
        )
        .unwrap();
    std::fs::remove_dir(&gone).unwrap();
    let (views, _) = sessions.list().await.unwrap();
    let c = find(&views, "01C");
    assert!(!c.resumable.ok);
    assert_eq!(
        c.resumable.reason.as_deref(),
        Some(format!("{gone_str} doesn't exist or isn't a folder.").as_str())
    );
    assert_eq!(c.agent_status, hub_agent_base::Status::Ok);

    let no_home = fx.open_with(None, fx.driver.clone());
    let (views, _) = no_home.list().await.unwrap();
    assert_eq!(views.len(), 3);
    for view in &views {
        let v = serde_json::to_value(view).unwrap();
        assert_eq!(v["state"], "ended");
        assert_eq!(v["agentStatus"], "cli_not_found");
        assert_eq!(v["agentHint"], hub_platform::NO_HOME_MESSAGE);
        assert_eq!(
            v["resumable"],
            json!({"ok": false, "reason": hub_platform::NO_HOME_MESSAGE})
        );
    }
}

#[tokio::test]
async fn view_has_turn_running() {
    use crate::sessions::live::tests::{delay, live, on_prompt};

    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "ended", START);
    fx.add_row("01B", &fx.ok, S2, "starting", START);
    let sessions = fx.open();
    let (views, _) = sessions.list().await.unwrap();
    for view in &views {
        let v = serde_json::to_value(view).unwrap();
        assert_eq!(v["turnRunning"], false, "{v}");
    }

    let mut script = live(
        json!({"agentSessionId": null, "delayMs": 100_000_000}),
        on_prompt(json!([])),
    );
    script["history"] = json!({ S2: {"items": []} });
    fx.write_script(script);
    let _resuming = {
        let sessions = sessions.clone();
        tokio::spawn(async move { sessions.resume("01B", None).await })
    };
    while !fx
        .driver
        .calls()
        .iter()
        .any(|c| matches!(c, hub_agent_base::session::script::ScriptCall::Start { .. }))
    {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let (views, _) = sessions.list().await.unwrap();
    let starting = serde_json::to_value(find(&views, "01B")).unwrap();
    assert_eq!(starting["state"], "running");
    assert_eq!(starting["turnRunning"], false);
    let ended = serde_json::to_value(find(&views, "01A")).unwrap();
    assert_eq!(ended["turnRunning"], false);

    fx.write_script(live(json!({}), on_prompt(json!([delay(100_000_000)]))));
    let mut sub = crate::sessions::live::tests::subscribe(&sessions).await;
    let id = sessions
        .create(&fx.ok.id, &fx.work_str(), "go")
        .await
        .unwrap()
        .id;
    crate::sessions::live::tests::until(&mut sub, "session.state", |e| {
        e["data"]["turnRunning"] == true
    })
    .await;
    let (views, _) = sessions.list().await.unwrap();
    let running = serde_json::to_value(find(&views, &id)).unwrap();
    assert_eq!(running["state"], "running");
    assert_eq!(running["turnRunning"], true);
}

#[tokio::test]
async fn view_has_background() {
    use crate::sessions::live::tests::{
        background, bg_item, live, on_prompt, subscribe, turn_done, until,
    };

    let a = bg_item("a", 1);
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "ended", START);
    fx.add_row("01B", &fx.ok, S2, "starting", START);
    let sessions = fx.open();
    let (views, _) = sessions.list().await.unwrap();
    for view in &views {
        let v = serde_json::to_value(view).unwrap();
        assert_eq!(v["background"], json!([]), "{v}");
    }

    let mut script = live(
        json!({"agentSessionId": null, "delayMs": 100_000_000}),
        on_prompt(json!([])),
    );
    script["history"] = json!({ S2: {"items": []} });
    fx.write_script(script);
    let _resuming = {
        let sessions = sessions.clone();
        tokio::spawn(async move { sessions.resume("01B", None).await })
    };
    while !fx
        .driver
        .calls()
        .iter()
        .any(|c| matches!(c, hub_agent_base::session::script::ScriptCall::Start { .. }))
    {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let (views, _) = sessions.list().await.unwrap();
    let starting = serde_json::to_value(find(&views, "01B")).unwrap();
    assert_eq!(starting["state"], "running");
    assert_eq!(starting["background"], json!([]));
    let ended = serde_json::to_value(find(&views, "01A")).unwrap();
    assert_eq!(ended["background"], json!([]));

    fx.write_script(live(
        json!({"agentSessionId": S3}),
        on_prompt(json!([background(json!([a])), turn_done()])),
    ));
    let mut sub = subscribe(&sessions).await;
    let id = sessions
        .create(&fx.ok.id, &fx.work_str(), "go")
        .await
        .unwrap()
        .id;
    until(&mut sub, "session.turn_ended", |e| {
        e["session"] == id.as_str()
    })
    .await;
    let updated = until(&mut sub, "session.updated", |e| e["session"] == id.as_str()).await;
    assert_eq!(updated.last().unwrap()["data"]["background"], json!([a]));
    let (views, _) = sessions.list().await.unwrap();
    let view = find(&views, &id);
    assert_eq!(
        view.background,
        serde_json::from_value::<Vec<hub_agent_base::session::BackgroundItem>>(json!([a])).unwrap()
    );
    assert_eq!(
        serde_json::to_value(view).unwrap()["background"],
        json!([a])
    );
}

#[tokio::test(start_paused = true)]
async fn a_session_alone_has_no_team() {
    use crate::sessions::live::tests::{subscribe, until_kind};
    use crate::sessions::tests::team::Rig;

    let rig = Rig::new();
    let mut sub = subscribe(&rig.sessions).await;
    let id = rig.create("hi").await;
    let added = until_kind(&mut sub, "session.added").await;
    for view in [&rig.listed(&id).await, &added.last().unwrap()["data"]] {
        for key in ["lead", "team", "report"] {
            assert_eq!(view.get(key), Some(&json!(null)), "{key}: {view}");
        }
    }
}
