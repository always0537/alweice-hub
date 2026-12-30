use std::path::Path;
use std::time::Duration;

use serde_json::json;

use super::*;
use crate::AgentEnv;
use crate::session::{BackgroundItem, BackgroundKind, PictureCall, PictureShown, ToolKind};

const ID1: &str = "8f1c2a4e-0000-4000-8000-000000000001";
const ID2: &str = "8f1c2a4e-0000-4000-8000-000000000002";
const ID3: &str = "8f1c2a4e-0000-4000-8000-000000000003";

fn env(home: &Path) -> AgentEnv {
    AgentEnv {
        home: home.to_path_buf(),
        search_path: None,
    }
}

fn ctx(env: &AgentEnv) -> AgentCtx<'_> {
    AgentCtx { env, dir: None }
}

fn write(path: &Path, script: &serde_json::Value) {
    std::fs::write(path, script.to_string()).unwrap();
}

fn designed_script() -> serde_json::Value {
    json!({
        "existing": [
            {"agentSessionId": ID1, "title": "Refactor main", "updatedAt": 1765180800},
            {"agentSessionId": ID2, "title": "", "updatedAt": null}
        ],
        "listError": null,
        "listHang": false,
        "history": {
            ID1: {
                "items": [{"type": "user", "text": "hi"}, {"type": "tool", "title": "Read a.rs", "ok": true}],
                "title": "Refactor main", "updatedAt": 1765181000
            },
            ID2: {"error": {"kind": "history_missing"}},
            ID3: {"hang": true}
        }
    })
}

#[tokio::test]
async fn script_answers_listing_and_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(&path, &designed_script());
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    assert_eq!(
        driver.list_existing(ctx(&env), dir.path()).await.unwrap(),
        [
            ExistingSession {
                agent_session_id: ID1.into(),
                title: "Refactor main".into(),
                updated_at: Some(1765180800),
            },
            ExistingSession {
                agent_session_id: ID2.into(),
                title: String::new(),
                updated_at: None,
            },
        ]
    );
    assert_eq!(
        driver.history(ctx(&env), ID1, dir.path()).await.unwrap(),
        Transcript {
            items: vec![
                Item::User {
                    text: "hi".into(),
                    sent: true,
                    mid_turn: false,
                    pictures: Vec::new(),
                    mail: None,
                    notes: Vec::new(),
                },
                Item::plain_tool("Read a.rs", Some(true), None),
            ],
            title: Some("Refactor main".into()),
            title_by_user: false,
            updated_at: Some(1765181000),
        }
    );
}

#[tokio::test]
async fn missing_keys_are_empty() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(
        &path,
        &json!({"history": {ID1: {"items": [], "title": null}}}),
    );
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    assert_eq!(
        driver.list_existing(ctx(&env), dir.path()).await,
        Ok(vec![])
    );
    assert_eq!(
        driver.history(ctx(&env), ID1, dir.path()).await,
        Ok(Transcript {
            items: vec![],
            title: None,
            title_by_user: false,
            updated_at: None,
        })
    );
}

#[tokio::test]
async fn history_title_by_user() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(
        &path,
        &json!({"history": {
            ID1: {"items": [], "title": "My name", "titleByUser": true},
            ID2: {"items": [], "title": "Claude's own", "titleByUser": false},
            ID3: {"items": [], "title": "Claude's own"}
        }}),
    );
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    for (id, want) in [(ID1, true), (ID2, false), (ID3, false)] {
        let transcript = driver.history(ctx(&env), id, dir.path()).await.unwrap();
        assert_eq!(transcript.title_by_user, want, "{id}");
    }
}

#[tokio::test]
async fn script_errors_map_to_driver_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());

    write(&path, &designed_script());
    assert_eq!(
        driver.history(ctx(&env), ID2, dir.path()).await,
        Err(DriverError::HistoryMissing)
    );
    assert_eq!(
        driver
            .history(
                ctx(&env),
                "8f1c2a4e-0000-4000-8000-000000000009",
                dir.path()
            )
            .await,
        Err(DriverError::HistoryMissing)
    );

    let cases = [
        (
            json!({"kind": "history_missing"}),
            DriverError::HistoryMissing,
        ),
        (json!({"kind": "cli_not_found"}), DriverError::CliNotFound),
        (
            json!({"kind": "spawn", "message": "exit code 1"}),
            DriverError::Spawn("exit code 1".into()),
        ),
        (
            json!({"kind": "protocol", "message": "bad"}),
            DriverError::Protocol("bad".into()),
        ),
        (
            json!({"kind": "rejected", "message": "no"}),
            DriverError::Rejected("no".into()),
        ),
        (
            json!({"kind": "exited", "message": "ignored"}),
            DriverError::Exited,
        ),
        (
            json!({"kind": "io", "message": "m"}),
            DriverError::Io("m".into()),
        ),
        (
            json!({"kind": "plugins", "message": "m"}),
            DriverError::Plugins("m".into()),
        ),
    ];
    for (error, want) in cases {
        write(
            &path,
            &json!({"listError": error, "history": {ID1: {"error": error}}}),
        );
        assert_eq!(
            driver.list_existing(ctx(&env), dir.path()).await,
            Err(want.clone()),
            "{error}"
        );
        assert_eq!(
            driver.history(ctx(&env), ID1, dir.path()).await,
            Err(want),
            "{error}"
        );
    }

    write(&path, &json!({"listError": {"kind": "nonsense"}}));
    assert!(matches!(
        driver.list_existing(ctx(&env), dir.path()).await,
        Err(DriverError::Protocol(_))
    ));
}

#[tokio::test]
async fn script_can_hang() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(&path, &designed_script());
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());
    let history = driver.history(ctx(&env), ID3, dir.path());
    assert!(
        tokio::time::timeout(Duration::from_millis(100), history)
            .await
            .is_err()
    );
    write(&path, &json!({"listHang": true}));
    let list = driver.list_existing(ctx(&env), dir.path());
    assert!(
        tokio::time::timeout(Duration::from_millis(100), list)
            .await
            .is_err()
    );
    // Both calls were recorded before hanging.
    assert_eq!(driver.calls().len(), 2);
}

#[tokio::test]
async fn script_is_read_again_on_each_call() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(&path, &designed_script());
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());
    assert_eq!(
        driver
            .list_existing(ctx(&env), dir.path())
            .await
            .unwrap()
            .len(),
        2
    );
    write(
        &path,
        &json!({"existing": [{"agentSessionId": ID3, "title": "Later", "updatedAt": 5}]}),
    );
    assert_eq!(
        driver.list_existing(ctx(&env), dir.path()).await.unwrap(),
        [ExistingSession {
            agent_session_id: ID3.into(),
            title: "Later".into(),
            updated_at: Some(5),
        }]
    );
    assert_eq!(
        driver.history(ctx(&env), ID1, dir.path()).await,
        Err(DriverError::HistoryMissing)
    );
}

#[tokio::test]
async fn script_records_calls() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(&path, &designed_script());
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    let account = dir.path().join("account");
    let cwd_a = dir.path().join("work-a");
    let cwd_b = dir.path().join("work-b");
    let with_dir = AgentCtx {
        env: &env,
        dir: Some(&account),
    };
    let _ = driver.history(with_dir, ID1, &cwd_a).await;
    let _ = driver.list_existing(ctx(&env), &cwd_b).await;
    assert_eq!(
        driver.calls(),
        [
            ScriptCall::History {
                agent_session_id: ID1.into(),
                cwd: cwd_a,
                dir: Some(account),
            },
            ScriptCall::ListExisting {
                cwd: cwd_b,
                dir: None,
            },
        ]
    );
}

#[tokio::test]
async fn broken_script_is_a_protocol_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());
    let is_protocol = |r: &Result<_, DriverError>| matches!(r, Err(DriverError::Protocol(m)) if m.starts_with("script: "));

    // Missing.
    assert!(is_protocol(
        &driver
            .list_existing(ctx(&env), dir.path())
            .await
            .map(|_| ())
    ));
    assert!(is_protocol(
        &driver.history(ctx(&env), ID1, dir.path()).await.map(|_| ())
    ));

    // Not JSON, and JSON of the wrong shape.
    for text in ["{not json", "[1, 2]", r#"{"existing": [{"title": 1}]}"#] {
        std::fs::write(&path, text).unwrap();
        assert!(
            is_protocol(
                &driver
                    .list_existing(ctx(&env), dir.path())
                    .await
                    .map(|_| ())
            ),
            "{text}"
        );
        assert!(
            is_protocol(&driver.history(ctx(&env), ID1, dir.path()).await.map(|_| ())),
            "{text}"
        );
    }

    // A history entry of the wrong shape.
    write(&path, &json!({"history": {ID1: {"items": "nope"}}}));
    assert!(is_protocol(
        &driver.history(ctx(&env), ID1, dir.path()).await.map(|_| ())
    ));
}

// Live sessions.

use crate::session::{
    LiveSession, Question, Reply, Request, RequestKind, RequestOption, RequestOutcome, StartSpec,
    TurnEnd, Variables, valid_session_id,
};

/// How long a test waits for an event that must come.
const EVENT_WAIT: Duration = Duration::from_secs(5);
/// How long a test waits to see that nothing comes.
const QUIET: Duration = Duration::from_millis(100);

fn spec(cwd: &Path, resume: Option<&str>) -> StartSpec {
    StartSpec {
        cwd: cwd.to_path_buf(),
        resume: resume.map(str::to_string),
        agent_mcp: None,
        plugins: None,
        variables: Variables::default(),
    }
}

async fn start(driver: &ScriptDriver, env: &AgentEnv, spec: StartSpec) -> Box<dyn LiveSession> {
    match driver.start(ctx(env), spec).await {
        Ok(live) => live,
        Err(e) => panic!("start failed: {e}"),
    }
}

async fn start_err(driver: &ScriptDriver, env: &AgentEnv, spec: StartSpec) -> DriverError {
    match driver.start(ctx(env), spec).await {
        Ok(_) => panic!("started"),
        Err(e) => e,
    }
}

async fn next(live: &mut Box<dyn LiveSession>) -> SessionEvent {
    tokio::time::timeout(EVENT_WAIT, live.next_event())
        .await
        .expect("an event in time")
        .expect("an event, not the end")
}

async fn quiet(live: &mut Box<dyn LiveSession>) {
    let got = tokio::time::timeout(QUIET, live.next_event()).await;
    assert!(got.is_err(), "unexpected {got:?}");
}

/// Starts a session and takes its `ready` event.
async fn ready(driver: &ScriptDriver, env: &AgentEnv, cwd: &Path) -> Box<dyn LiveSession> {
    let mut live = start(driver, env, spec(cwd, None)).await;
    assert!(matches!(next(&mut live).await, SessionEvent::Ready { .. }));
    live
}

fn text(message_id: &str, delta: &str) -> SessionEvent {
    SessionEvent::Text {
        message_id: message_id.into(),
        delta: delta.into(),
    }
}

fn text_step(delta: &str) -> serde_json::Value {
    json!({"type": "text", "data": {"messageId": "m1", "delta": delta}})
}

fn done() -> SessionEvent {
    SessionEvent::TurnEnded(TurnEnd::Done)
}

fn option(id: &str, label: &str) -> RequestOption {
    RequestOption {
        id: id.into(),
        label: label.into(),
        role: None,
    }
}

fn choice(id: &str, name: &str) -> Choice {
    Choice {
        id: id.into(),
        name: name.into(),
    }
}

fn permission(id: &str) -> Request {
    Request {
        request_id: id.into(),
        kind: RequestKind::Permission,
        title: "Run cargo test".into(),
        body: None,
        options: vec![option("allow", "Allow once"), option("deny", "Deny")],
        questions: vec![],
    }
}

fn request_step(request: &Request) -> serde_json::Value {
    json!({"type": "request", "data": request})
}

fn cancelled(id: &str) -> SessionEvent {
    SessionEvent::RequestClosed {
        request_id: id.into(),
        outcome: RequestOutcome::Cancelled,
        label: None,
        by: None,
    }
}

fn pick(option_id: &str) -> Answer {
    Answer::Option {
        option_id: option_id.into(),
    }
}

#[tokio::test]
async fn script_starts_a_new_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(
        &path,
        &json!({"live": {"start": {
            "models": [{"id": "default", "name": "Default"}, {"id": "fast", "name": "Fast"}],
            "model": "default",
            "modes": [{"id": "default", "name": "Ask before edits"}, {"id": "plan", "name": "Plan"}],
            "mode": "plan",
            "efforts": [{"id": "low", "name": "Low"}],
            "effort": "low",
            "events": [text_step("hello")]
        }}}),
    );
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    let cwd = dir.path().join("work");
    let mut live = start(&driver, &env, spec(&cwd, None)).await;
    let id = live.agent_session_id().to_string();
    assert!(valid_session_id(&id), "{id}");
    assert_eq!(
        next(&mut live).await,
        SessionEvent::Ready {
            agent_session_id: id.clone(),
            models: vec![choice("default", "Default"), choice("fast", "Fast")],
            model: Some("default".into()),
            modes: vec![
                choice("default", "Ask before edits"),
                choice("plan", "Plan")
            ],
            mode: Some("plan".into()),
            efforts: vec![choice("low", "Low")],
            effort: Some("low".into()),
        }
    );
    assert_eq!(next(&mut live).await, text("m1", "hello"));

    let other = start(&driver, &env, spec(&cwd, None)).await;
    assert_ne!(other.agent_session_id(), id);
    assert!(valid_session_id(other.agent_session_id()));

    assert_eq!(
        driver.calls()[0],
        ScriptCall::Start {
            cwd,
            resume: None,
            dir: None,
            agent_mcp: None,
            plugins: None,
        }
    );
}

#[tokio::test]
async fn script_resumes_with_history_first() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(
        &path,
        &json!({
            "history": {
                ID1: {"items": [{"type": "user", "text": "hi"}], "title": "T"},
                ID2: {"error": {"kind": "spawn", "message": "x"}}
            },
            "live": {"start": {"agentSessionId": ID3}}
        }),
    );
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    let mut live = start(&driver, &env, spec(dir.path(), Some(ID1))).await;
    assert_eq!(live.agent_session_id(), ID1);
    assert_eq!(
        next(&mut live).await,
        SessionEvent::History {
            items: vec![Item::User {
                text: "hi".into(),
                sent: true,
                mid_turn: false,
                pictures: Vec::new(),
                mail: None,
                notes: Vec::new(),
            }],
        }
    );
    assert!(matches!(
        next(&mut live).await,
        SessionEvent::Ready { agent_session_id, .. } if agent_session_id == ID1
    ));
    assert_eq!(
        start_err(&driver, &env, spec(dir.path(), Some(ID2))).await,
        DriverError::Spawn("x".into())
    );
    assert_eq!(
        start_err(
            &driver,
            &env,
            spec(dir.path(), Some("8f1c2a4e-0000-4000-8000-000000000009"))
        )
        .await,
        DriverError::HistoryMissing
    );
    // A new session takes the script's id.
    let new = start(&driver, &env, spec(dir.path(), None)).await;
    assert_eq!(new.agent_session_id(), ID3);
    assert_eq!(
        driver.calls()[0],
        ScriptCall::Start {
            cwd: dir.path().to_path_buf(),
            resume: Some(ID1.into()),
            dir: None,
            agent_mcp: None,
            plugins: None,
        }
    );
}

#[tokio::test(start_paused = true)]
async fn script_start_errors_hangs_and_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());

    write(
        &path,
        &json!({"live": {"start": {"error": {"kind": "rejected", "message": "no"}}}}),
    );
    assert_eq!(
        start_err(&driver, &env, spec(dir.path(), None)).await,
        DriverError::Rejected("no".into())
    );
    write(
        &path,
        &json!({"live": {"start": {"error": {"kind": "cli_not_found"}}}}),
    );
    assert_eq!(
        start_err(&driver, &env, spec(dir.path(), None)).await,
        DriverError::CliNotFound
    );

    write(&path, &json!({"live": {"start": {"hang": true}}}));
    assert!(
        tokio::time::timeout(QUIET, driver.start(ctx(&env), spec(dir.path(), None)))
            .await
            .is_err()
    );

    write(&path, &json!({"live": {"start": {"delayMs": 300}}}));
    let mut starting = driver.start(ctx(&env), spec(dir.path(), None));
    assert!(
        tokio::time::timeout(Duration::from_millis(299), &mut starting)
            .await
            .is_err()
    );
    let started = tokio::time::timeout(Duration::from_millis(2), &mut starting).await;
    assert!(matches!(started, Ok(Ok(_))));

    write(&path, &json!({}));
    let mut live = start(&driver, &env, spec(dir.path(), None)).await;
    let id = live.agent_session_id().to_string();
    assert_eq!(
        next(&mut live).await,
        SessionEvent::Ready {
            agent_session_id: id,
            models: vec![],
            model: None,
            modes: vec![],
            mode: None,
            efforts: vec![],
            effort: None,
        }
    );
    quiet(&mut live).await;

    write(
        &path,
        &json!({"live": {"start": {"events": [{"nope": 1}]}}}),
    );
    assert!(matches!(
        start_err(&driver, &env, spec(dir.path(), None)).await,
        DriverError::Protocol(m) if m.starts_with("script: ")
    ));
}

#[tokio::test(start_paused = true)]
async fn script_prompt_follows_the_first_matching_rule() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(
        &path,
        &json!({"live": {"prompts": [
            {"match": "tool", "steps": [
                {"type": "tool_call", "data": {"toolCallId": "t1", "title": "Read a.rs"}},
                {"delayMs": 50},
                {"type": "tool_result", "data": {"toolCallId": "t1", "ok": true}},
                {"type": "turn_ended", "data": {"reason": "done"}}
            ]},
            {"match": "tool", "steps": [text_step("second rule")]}
        ]}}),
    );
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    let mut live = ready(&driver, &env, dir.path()).await;
    live.prompt(&Prompt::from("use a tool")).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    assert_eq!(
        next(&mut live).await,
        SessionEvent::plain_tool_call("t1", "Read a.rs")
    );
    let before = tokio::time::Instant::now();
    assert_eq!(
        next(&mut live).await,
        SessionEvent::plain_tool_result("t1", true)
    );
    assert!(before.elapsed() >= Duration::from_millis(50));
    assert_eq!(next(&mut live).await, done());

    live.prompt(&Prompt::from("hi")).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    assert_eq!(next(&mut live).await, done());
    quiet(&mut live).await;

    let id = live.agent_session_id().to_string();
    let prompts: Vec<_> = driver
        .calls()
        .into_iter()
        .filter(|call| matches!(call, ScriptCall::Prompt { .. }))
        .collect();
    assert_eq!(
        prompts,
        [
            ScriptCall::Prompt {
                agent_session_id: id.clone(),
                text: "use a tool".into(),
                pictures: Vec::new(),
            },
            ScriptCall::Prompt {
                agent_session_id: id,
                text: "hi".into(),
                pictures: Vec::new(),
            },
        ]
    );
}

#[tokio::test]
async fn script_answer_closes_the_request_with_its_label() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let question = |id: &str, multi: bool| Question {
        id: id.into(),
        text: "Which?".into(),
        options: vec![
            option("0", "a.rs"),
            option("1", "b.rs"),
            option("2", "c.rs"),
        ],
        multi,
        own: true,
    };
    let two_questions = Request {
        request_id: "q2".into(),
        kind: RequestKind::Question,
        title: "Pick".into(),
        body: None,
        options: vec![],
        questions: vec![question("0", false), question("1", false)],
    };
    let multi = Request {
        request_id: "q3".into(),
        questions: vec![question("0", true)],
        ..two_questions.clone()
    };
    write(
        &path,
        &json!({"live": {
            "prompts": [
                {"match": "ask", "steps": [request_step(&permission("q1"))]},
                {"match": "pick", "steps": [request_step(&two_questions)]},
                {"match": "multi", "steps": [request_step(&multi)]}
            ],
            "answers": [{"match": "allow", "steps": [{"type": "turn_ended", "data": {"reason": "done"}}]}]
        }}),
    );
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    let mut live = ready(&driver, &env, dir.path()).await;

    live.prompt(&Prompt::from("ask")).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    assert_eq!(
        next(&mut live).await,
        SessionEvent::Request(permission("q1"))
    );
    live.answer("q1", pick("allow")).await.unwrap();
    assert_eq!(
        next(&mut live).await,
        SessionEvent::RequestClosed {
            request_id: "q1".into(),
            outcome: RequestOutcome::Answered,
            label: Some("Allow once".into()),
            by: None,
        }
    );
    assert_eq!(next(&mut live).await, done());

    let answers = |pairs: &[(&str, &[&str])]| Answer::Answers {
        answers: pairs
            .iter()
            .map(|(q, ids)| (q.to_string(), ids.iter().map(|id| id.to_string()).collect()))
            .collect(),
        own: Default::default(),
    };
    live.prompt(&Prompt::from("pick")).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    assert_eq!(next(&mut live).await, SessionEvent::Request(two_questions));
    live.answer("q2", answers(&[("0", &["1"]), ("1", &["2"])]))
        .await
        .unwrap();
    assert_eq!(
        next(&mut live).await,
        SessionEvent::RequestClosed {
            request_id: "q2".into(),
            outcome: RequestOutcome::Answered,
            label: Some("b.rs; c.rs".into()),
            by: None,
        }
    );
    // No answer rule matches: nothing else.
    quiet(&mut live).await;

    live.prompt(&Prompt::from("multi")).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    assert_eq!(next(&mut live).await, SessionEvent::Request(multi));
    live.answer("q3", answers(&[("0", &["0", "2"])]))
        .await
        .unwrap();
    assert_eq!(
        next(&mut live).await,
        SessionEvent::RequestClosed {
            request_id: "q3".into(),
            outcome: RequestOutcome::Answered,
            label: Some("a.rs, c.rs".into()),
            by: None,
        }
    );

    assert!(matches!(
        live.answer("q9", pick("allow")).await,
        Err(DriverError::Protocol(_))
    ));
    // A closed request cannot be answered again.
    assert!(matches!(
        live.answer("q1", pick("allow")).await,
        Err(DriverError::Protocol(_))
    ));
    quiet(&mut live).await;
    let id = live.agent_session_id().to_string();
    assert!(driver.calls().contains(&ScriptCall::Answer {
        agent_session_id: id,
        request_id: "q1".into(),
        answer: pick("allow"),
    }));
}

#[tokio::test(start_paused = true)]
async fn script_interrupt_replies_cancels_and_ends_the_turn() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());
    let script = |interrupt: serde_json::Value| {
        json!({"live": {
            "prompts": [{"match": "ask", "steps": [
                request_step(&permission("q1")),
                {"delayMs": 1000},
                text_step("late"),
                {"type": "turn_ended", "data": {"reason": "done"}}
            ]}],
            "interrupt": interrupt
        }})
    };
    async fn asked(live: &mut Box<dyn LiveSession>) {
        live.prompt(&Prompt::from("ask")).await.unwrap();
        assert_eq!(next(live).await, SessionEvent::TurnStarted {});
        assert_eq!(next(live).await, SessionEvent::Request(permission("q1")));
    }

    // Default: the reply comes with the first event, the request is cancelled, the turn ends,
    // and the steps not handed out are gone.
    write(&path, &script(json!({})));
    let mut live = ready(&driver, &env, dir.path()).await;
    asked(&mut live).await;
    let mut rx = live.interrupt().await.unwrap();
    assert!(rx.try_recv().is_err());
    assert_eq!(next(&mut live).await, cancelled("q1"));
    assert_eq!(rx.try_recv(), Ok(Ok(())));
    assert_eq!(
        next(&mut live).await,
        SessionEvent::TurnEnded(TurnEnd::Interrupted)
    );
    quiet(&mut live).await;
    // No turn running: no turn_ended.
    let rx = live.interrupt().await.unwrap();
    quiet(&mut live).await;
    assert_eq!(rx.await, Ok(Ok(())));

    // endTurn false: only the request is cancelled.
    write(&path, &script(json!({"endTurn": false})));
    let mut live = ready(&driver, &env, dir.path()).await;
    asked(&mut live).await;
    let rx = live.interrupt().await.unwrap();
    assert_eq!(next(&mut live).await, cancelled("q1"));
    quiet(&mut live).await;
    assert_eq!(rx.await, Ok(Ok(())));

    // The steps of the interrupt come after the cancelled requests.
    write(&path, &script(json!({"steps": [text_step("stopped")]})));
    let mut live = ready(&driver, &env, dir.path()).await;
    asked(&mut live).await;
    let _rx = live.interrupt().await.unwrap();
    assert_eq!(next(&mut live).await, cancelled("q1"));
    assert_eq!(next(&mut live).await, text("m1", "stopped"));
    assert_eq!(
        next(&mut live).await,
        SessionEvent::TurnEnded(TurnEnd::Interrupted)
    );

    // reject: the turn goes on as it was.
    write(
        &path,
        &script(json!({"reply": "reject", "message": "busy"})),
    );
    let mut live = ready(&driver, &env, dir.path()).await;
    asked(&mut live).await;
    let rx = live.interrupt().await.unwrap();
    assert_eq!(next(&mut live).await, text("m1", "late"));
    assert_eq!(next(&mut live).await, done());
    quiet(&mut live).await;
    assert_eq!(rx.await, Ok(Err(DriverError::Rejected("busy".into()))));

    // hang: no reply until the session ends.
    write(&path, &script(json!({"reply": "hang"})));
    let mut live = ready(&driver, &env, dir.path()).await;
    asked(&mut live).await;
    let mut rx = live.interrupt().await.unwrap();
    assert!(tokio::time::timeout(QUIET, &mut rx).await.is_err());
    live.kill();
    assert!(rx.await.is_err());
    assert_eq!(
        next(&mut live).await,
        SessionEvent::Exited {
            reason: Some("terminated".into())
        }
    );

    // delayMs: the reply and what follows come that much later.
    write(&path, &script(json!({"delayMs": 300})));
    let mut live = ready(&driver, &env, dir.path()).await;
    asked(&mut live).await;
    let mut rx = live.interrupt().await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(299), live.next_event())
            .await
            .is_err()
    );
    assert!(rx.try_recv().is_err());
    assert_eq!(next(&mut live).await, cancelled("q1"));
    assert_eq!(rx.try_recv(), Ok(Ok(())));

    let interrupts = driver
        .calls()
        .into_iter()
        .filter(|call| matches!(call, ScriptCall::Interrupt { .. }))
        .count();
    assert_eq!(interrupts, 7);
}

/// `set_model`, `set_mode` or `set_effort` with `m2`, by the script key of its switch.
async fn switch(live: &mut Box<dyn LiveSession>, key: &str) -> Result<Reply, DriverError> {
    match key {
        "setModel" => live.set_model("m2").await,
        "setMode" => live.set_mode("m2").await,
        _ => live.set_effort("m2").await,
    }
}

#[tokio::test]
async fn script_switches_reply_through_next_event() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());
    for (key, changed) in [
        (
            "setModel",
            SessionEvent::ModelChanged { model: "m2".into() },
        ),
        ("setMode", SessionEvent::ModeChanged { mode: "m2".into() }),
        (
            "setEffort",
            SessionEvent::EffortChanged {
                efforts: vec![choice("m2", "Two")],
                effort: Some("m2".into()),
            },
        ),
    ] {
        let start = json!({"efforts": [{"id": "m2", "name": "Two"}]});
        write(
            &path,
            &json!({"live": {"start": start, key: {"reply": "ok"}}}),
        );
        let mut live = ready(&driver, &env, dir.path()).await;
        let mut rx = switch(&mut live, key).await.unwrap();
        assert!(rx.try_recv().is_err(), "{key}: replied before next_event");
        assert_eq!(next(&mut live).await, changed, "{key}");
        assert_eq!(rx.try_recv(), Ok(Ok(())), "{key}");

        write(
            &path,
            &json!({"live": {key: {"reply": "reject", "message": "no"}}}),
        );
        let rx = switch(&mut live, key).await.unwrap();
        quiet(&mut live).await;
        assert_eq!(
            rx.await,
            Ok(Err(DriverError::Rejected("no".into()))),
            "{key}"
        );

        write(&path, &json!({"live": {key: {"reply": "hang"}}}));
        let mut rx = switch(&mut live, key).await.unwrap();
        assert!(tokio::time::timeout(QUIET, &mut rx).await.is_err(), "{key}");
        live.kill();
        assert!(matches!(next(&mut live).await, SessionEvent::Exited { .. }));
        assert!(rx.await.is_err(), "{key}: the sender was dropped");
        assert_eq!(
            switch(&mut live, key).await.err(),
            Some(DriverError::Exited)
        );
    }
    let id_calls: Vec<_> = driver
        .calls()
        .into_iter()
        .filter(|call| {
            matches!(
                call,
                ScriptCall::SetModel { .. }
                    | ScriptCall::SetMode { .. }
                    | ScriptCall::SetEffort { .. }
            )
        })
        .collect();
    assert_eq!(id_calls.len(), 9);
}

#[tokio::test(start_paused = true)]
async fn script_rename_answers_as_told() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());
    let cases = [
        (json!({"rename": {"result": "done"}}), Ok(Renamed::Done)),
        (
            json!({"rename": {"result": "not_supported"}}),
            Ok(Renamed::NotSupported),
        ),
        (json!({}), Ok(Renamed::NotSupported)),
        (
            json!({"rename": {"result": "done", "error": {"kind": "io", "message": "m"}}}),
            Err(DriverError::Io("m".into())),
        ),
    ];
    for (script, want) in cases {
        write(&path, &script);
        assert_eq!(
            driver.rename(ctx(&env), ID1, dir.path(), "N").await,
            want,
            "{script}"
        );
    }

    write(
        &path,
        &json!({"rename": {"result": "done", "error": {"kind": "io"}, "hang": true}}),
    );
    let rename = driver.rename(ctx(&env), ID1, dir.path(), "N");
    assert!(tokio::time::timeout(QUIET, rename).await.is_err());

    // Recorded before the script is read; a script that cannot be read is a protocol error.
    std::fs::remove_file(&path).unwrap();
    assert!(matches!(
        driver.rename(ctx(&env), ID1, dir.path(), "N").await,
        Err(DriverError::Protocol(m)) if m.starts_with("script: ")
    ));
    let renames = driver
        .calls()
        .into_iter()
        .filter(|call| matches!(call, ScriptCall::Rename { .. }))
        .count();
    assert_eq!(renames, 6);
}

#[tokio::test(start_paused = true)]
async fn script_live_rename_answers_as_told() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());
    let prompts = json!([{"steps": [
        {"type": "title", "data": {"title": "Claude's own", "byUser": false}},
        {"type": "turn_ended", "data": {"reason": "done"}}
    ]}]);

    // `ok`: only the answer, then a prompt's turn has nothing more than its steps.
    write(
        &path,
        &json!({"live": {"rename": {"reply": "ok"}, "prompts": prompts}}),
    );
    let mut live = ready(&driver, &env, dir.path()).await;
    let mut rx = live.rename("My name").await.unwrap().expect("a reply");
    assert!(rx.try_recv().is_err(), "replied before next_event");
    quiet(&mut live).await;
    assert_eq!(rx.try_recv(), Ok(Ok(())));
    live.prompt(&Prompt::from("hi")).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    assert_eq!(
        next(&mut live).await,
        SessionEvent::Title {
            title: "Claude's own".into(),
            by_user: false,
        }
    );
    assert_eq!(next(&mut live).await, done());
    quiet(&mut live).await;

    // `ok` after `delayMs`.
    write(
        &path,
        &json!({"live": {"rename": {"reply": "ok", "delayMs": 300}}}),
    );
    let mut rx = live.rename("My name").await.unwrap().expect("a reply");
    quiet(&mut live).await;
    assert!(rx.try_recv().is_err(), "replied before its delay");
    let rest = tokio::time::timeout(Duration::from_millis(400), live.next_event()).await;
    assert!(rest.is_err(), "unexpected {rest:?}");
    assert_eq!(rx.try_recv(), Ok(Ok(())));

    // `reject`.
    write(
        &path,
        &json!({"live": {"rename": {"reply": "reject", "message": "no"}}}),
    );
    let rx = live.rename("My name").await.unwrap().expect("a reply");
    quiet(&mut live).await;
    assert_eq!(rx.await, Ok(Err(DriverError::Rejected("no".into()))));

    // `not_supported`, or nothing said.
    for script in [
        json!({"live": {"rename": {"reply": "not_supported"}}}),
        json!({"live": {}}),
    ] {
        write(&path, &script);
        assert!(matches!(live.rename("My name").await, Ok(None)), "{script}");
    }
    quiet(&mut live).await;

    // `hang`: never; the sender goes when the session ends, and then it is exited.
    write(&path, &json!({"live": {"rename": {"reply": "hang"}}}));
    let mut rx = live.rename("My name").await.unwrap().expect("a reply");
    assert!(tokio::time::timeout(QUIET, &mut rx).await.is_err());
    live.kill();
    assert!(matches!(next(&mut live).await, SessionEvent::Exited { .. }));
    assert!(rx.await.is_err(), "the sender was dropped");
    assert_eq!(
        live.rename("My name").await.err(),
        Some(DriverError::Exited)
    );
}

/// The outcome of one `listExisting` script, asked of a new live session, and that session.
async fn live_list(
    list_existing: serde_json::Value,
) -> (
    Box<dyn LiveSession>,
    Result<Option<crate::session::ListReply>, DriverError>,
    ScriptDriver,
) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    // The top-level list is another one: it must never be what a live session answers.
    let mut script = designed_script();
    script["live"] = json!({ "listExisting": list_existing });
    write(&path, &script);
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    let mut live = ready(&driver, &env, dir.path()).await;
    let asked = live.list_existing().await;
    (live, asked, driver)
}

#[tokio::test(start_paused = true)]
async fn script_live_list_ok() {
    let (mut live, asked, driver) = live_list(json!({
        "reply": "ok",
        "delayMs": 300,
        "existing": [{"agentSessionId": ID3, "title": "Live", "updatedAt": 5}],
    }))
    .await;
    let mut rx = asked.unwrap().expect("a reply");
    quiet(&mut live).await;
    assert!(rx.try_recv().is_err(), "replied before its delay");
    let rest = tokio::time::timeout(Duration::from_millis(400), live.next_event()).await;
    assert!(rest.is_err(), "unexpected {rest:?}");
    assert_eq!(
        rx.try_recv(),
        Ok(Ok(vec![ExistingSession {
            agent_session_id: ID3.into(),
            title: "Live".into(),
            updated_at: Some(5),
        }]))
    );

    let call = driver.calls().pop().unwrap();
    let id = live.agent_session_id();
    assert_eq!(
        serde_json::to_value(&call).unwrap(),
        json!({"call": "live_list_existing", "agentSessionId": id})
    );
}

#[tokio::test(start_paused = true)]
async fn script_live_list_reject() {
    let (mut live, asked, _driver) = live_list(json!({"reply": "reject", "message": "no"})).await;
    let rx = asked.unwrap().expect("a reply");
    quiet(&mut live).await;
    assert_eq!(rx.await, Ok(Err(DriverError::Rejected("no".into()))));
}

#[tokio::test(start_paused = true)]
async fn script_live_list_hang() {
    let (mut live, asked, _driver) = live_list(json!({"reply": "hang"})).await;
    let mut rx = asked.unwrap().expect("a reply");
    quiet(&mut live).await;
    assert!(tokio::time::timeout(QUIET, &mut rx).await.is_err());
    live.kill();
    assert!(matches!(next(&mut live).await, SessionEvent::Exited { .. }));
    assert!(rx.await.is_err(), "the sender was dropped");
    assert_eq!(live.list_existing().await.err(), Some(DriverError::Exited));
}

#[tokio::test(start_paused = true)]
async fn script_live_list_not_supported() {
    for list_existing in [json!({"reply": "not_supported"}), json!({})] {
        let (mut live, asked, _driver) = live_list(list_existing).await;
        assert!(matches!(asked, Ok(None)));
        quiet(&mut live).await;
    }
}

#[tokio::test]
async fn script_sessions_end_by_close_kill_or_themselves() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());

    write(&path, &json!({}));
    let mut live = ready(&driver, &env, dir.path()).await;
    live.close().await;
    assert_eq!(next(&mut live).await, SessionEvent::Exited { reason: None });
    assert_eq!(live.next_event().await, None);
    assert_eq!(live.next_event().await, None);

    // An interrupt after close or kill, before the end was handed out, still ends the session.
    for kill in [false, true] {
        let mut live = ready(&driver, &env, dir.path()).await;
        if kill {
            live.kill();
        } else {
            live.close().await;
        }
        let rx = live.interrupt().await.unwrap();
        assert!(matches!(next(&mut live).await, SessionEvent::Exited { .. }));
        // The session ended first: the reply is dropped with it.
        assert!(rx.await.is_err());
        assert_eq!(live.next_event().await, None);
    }

    write(&path, &json!({"live": {"close": {"exit": false}}}));
    let mut live = ready(&driver, &env, dir.path()).await;
    live.close().await;
    quiet(&mut live).await;
    live.kill();
    assert_eq!(
        next(&mut live).await,
        SessionEvent::Exited {
            reason: Some("terminated".into())
        }
    );
    assert_eq!(live.next_event().await, None);

    write(
        &path,
        &json!({"live": {"prompts": [{"steps": [
            text_step("bye"),
            {"type": "exited", "data": {"reason": "exit code 1: boom"}},
            text_step("never")
        ]}]}}),
    );
    let mut live = ready(&driver, &env, dir.path()).await;
    live.prompt(&Prompt::from("go")).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    assert_eq!(next(&mut live).await, text("m1", "bye"));
    assert_eq!(
        next(&mut live).await,
        SessionEvent::Exited {
            reason: Some("exit code 1: boom".into())
        }
    );
    assert_eq!(live.next_event().await, None);
    assert_eq!(
        live.prompt(&Prompt::from("again")).await,
        Err(DriverError::Exited)
    );
    assert_eq!(
        live.answer("q1", pick("allow")).await,
        Err(DriverError::Exited)
    );
    assert_eq!(live.interrupt().await.err(), Some(DriverError::Exited));
    let id = live.agent_session_id().to_string();
    let calls = driver.calls();
    assert!(
        calls.contains(&ScriptCall::Close {
            agent_session_id: calls
                .iter()
                .find_map(|call| match call {
                    ScriptCall::Close { agent_session_id } => Some(agent_session_id.clone()),
                    _ => None,
                })
                .unwrap(),
        })
    );
    assert!(!calls.contains(&ScriptCall::Prompt {
        agent_session_id: id,
        text: "again".into(),
        pictures: Vec::new(),
    }));
}

#[tokio::test(start_paused = true)]
async fn script_next_event_survives_being_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(
        &path,
        &json!({"live": {"start": {"events": [
            text_step("a"),
            {"delayMs": 100},
            text_step("b"),
            text_step("c")
        ]}}}),
    );
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    let mut live = ready(&driver, &env, dir.path()).await;
    let begin = tokio::time::Instant::now();
    let mut got = Vec::new();
    let mut cancelled = 0;
    while cancelled < 20 {
        tokio::select! {
            biased;
            _ = tokio::time::sleep(Duration::from_millis(10)) => cancelled += 1,
            event = live.next_event() => got.push((event.unwrap(), begin.elapsed())),
        }
    }
    while got.len() < 3 {
        got.push((next(&mut live).await, begin.elapsed()));
    }
    let texts: Vec<_> = got.iter().map(|(event, _)| event.clone()).collect();
    assert_eq!(texts, [text("m1", "a"), text("m1", "b"), text("m1", "c")]);
    // The delay ran once, not again after each cancelled call.
    let b_at = got[1].1;
    assert!(
        b_at >= Duration::from_millis(100) && b_at < Duration::from_millis(200),
        "{b_at:?}"
    );
    quiet(&mut live).await;
}

#[tokio::test]
async fn script_is_read_again_on_each_command() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let rule =
        |delta: &str| json!({"live": {"prompts": [{"match": "x", "steps": [text_step(delta)]}]}});
    write(&path, &rule("one"));
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());
    let mut live = ready(&driver, &env, dir.path()).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    assert_eq!(next(&mut live).await, text("m1", "one"));
    write(&path, &rule("two"));
    live.prompt(&Prompt::from("x")).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    assert_eq!(next(&mut live).await, text("m1", "two"));

    // A script that cannot be read fails the command, which is still recorded.
    std::fs::write(&path, "{not json").unwrap();
    assert!(matches!(
        live.prompt(&Prompt::from("x")).await,
        Err(DriverError::Protocol(m)) if m.starts_with("script: ")
    ));
    assert_eq!(
        driver
            .calls()
            .iter()
            .filter(|call| matches!(call, ScriptCall::Prompt { .. }))
            .count(),
        3
    );
}

fn log_lines(path: &Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[tokio::test]
async fn script_appends_calls_to_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let log = dir.path().join("calls.jsonl");
    write(&path, &json!({"log": log}));
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());
    let cwd = dir.path().join("work");
    let mut live = start(&driver, &env, spec(&cwd, None)).await;
    let id = live.agent_session_id().to_string();
    live.prompt(&Prompt::from("hi")).await.unwrap();
    // kill reads no script: it logs to the path read before, even once the script is gone.
    std::fs::remove_file(&path).unwrap();
    live.kill();
    assert_eq!(
        log_lines(&log),
        [
            json!({"call": "start", "cwd": cwd, "resume": null, "dir": null}),
            json!({"call": "prompt", "agentSessionId": id, "text": "hi"}),
            json!({"call": "kill", "agentSessionId": id}),
        ]
    );

    // Every call, with its fields in camelCase.
    write(
        &path,
        &json!({"log": log, "live": {"prompts": [{"steps": [request_step(&permission("q1"))]}]}}),
    );
    std::fs::remove_file(&log).unwrap();
    let mut live = ready(&driver, &env, dir.path()).await;
    let id = live.agent_session_id().to_string();
    live.prompt(&Prompt::from("ask")).await.unwrap();
    next(&mut live).await;
    next(&mut live).await;
    live.answer("q1", pick("allow")).await.unwrap();
    drop(live.interrupt().await.unwrap());
    drop(live.set_model("m2").await.unwrap());
    drop(live.set_mode("plan").await.unwrap());
    drop(live.set_effort("low").await.unwrap());
    live.close().await;
    let _ = driver.list_existing(ctx(&env), &cwd).await;
    let _ = driver.history(ctx(&env), ID1, &cwd).await;
    let lines = log_lines(&log);
    assert_eq!(
        lines[2..],
        [
            json!({"call": "answer", "agentSessionId": id, "requestId": "q1", "answer": {"optionId": "allow"}}),
            json!({"call": "interrupt", "agentSessionId": id}),
            json!({"call": "set_model", "agentSessionId": id, "model": "m2"}),
            json!({"call": "set_mode", "agentSessionId": id, "mode": "plan"}),
            json!({"call": "set_effort", "agentSessionId": id, "effort": "low"}),
            json!({"call": "close", "agentSessionId": id}),
            json!({"call": "list_existing", "cwd": cwd, "dir": null}),
            json!({"call": "history", "agentSessionId": ID1, "cwd": cwd, "dir": null}),
        ]
    );

    // No log: no file is written.
    let quiet_dir = tempfile::tempdir().unwrap();
    let quiet_script = quiet_dir.path().join("script.json");
    write(&quiet_script, &json!({}));
    let quiet_driver = ScriptDriver::new(quiet_script);
    let mut live = start(&quiet_driver, &env, spec(&cwd, None)).await;
    live.prompt(&Prompt::from("hi")).await.unwrap();
    live.kill();
    let files: Vec<_> = std::fs::read_dir(quiet_dir.path()).unwrap().collect();
    assert_eq!(files.len(), 1);

    // A log that cannot be written changes nothing else.
    write(&path, &json!({"log": dir.path()}));
    let before = driver.calls().len();
    let mut live = start(&driver, &env, spec(&cwd, None)).await;
    live.prompt(&Prompt::from("hi")).await.unwrap();
    live.kill();
    assert!(matches!(next(&mut live).await, SessionEvent::Exited { .. }));
    assert_eq!(driver.calls().len(), before + 3);

    // A stop of one piece of background work.
    write(&path, &json!({"log": log}));
    let mut live = ready(&driver, &env, dir.path()).await;
    let id = live.agent_session_id().to_string();
    drop(live.stop_task("b1").await.unwrap());
    assert_eq!(
        log_lines(&log).last().unwrap(),
        &json!({"call": "stop_task", "agentSessionId": id, "taskId": "b1"})
    );

    // Renames: of a live session, and of one not running.
    write(
        &path,
        &json!({"log": log, "live": {"rename": {"reply": "ok"}}}),
    );
    std::fs::remove_file(&log).unwrap();
    let mut live = ready(&driver, &env, dir.path()).await;
    let id = live.agent_session_id().to_string();
    drop(live.rename("Live name").await.unwrap());
    let _ = driver.rename(ctx(&env), ID1, &cwd, "Kept name").await;
    assert_eq!(
        log_lines(&log)[1..],
        [
            json!({"call": "live_rename", "agentSessionId": id, "title": "Live name"}),
            json!({"call": "rename", "agentSessionId": ID1, "title": "Kept name"}),
        ]
    );
    let calls = driver.calls();
    assert_eq!(
        calls[calls.len() - 2..],
        [
            ScriptCall::LiveRename {
                agent_session_id: id,
                title: "Live name".into(),
            },
            ScriptCall::Rename {
                agent_session_id: ID1.into(),
                title: "Kept name".into(),
            },
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn script_tool_events_carry_details() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(
        &path,
        &json!({"live": {"prompts": [{"steps": [
            {"type": "tool_call", "data": {"toolCallId": "t1", "title": "Read a.rs"}},
            {"type": "tool_call", "data": {
                "toolCallId": "t2", "title": "Edit a.rs", "kind": "edit", "target": "a.rs",
                "diff": {"path": "a.rs", "oldText": "a", "newText": "b"}
            }},
            {"type": "turn_ended", "data": {"reason": "done"}}
        ]}]}}),
    );
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    let mut live = ready(&driver, &env, dir.path()).await;
    live.prompt(&Prompt::from("go")).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    assert_eq!(
        next(&mut live).await,
        SessionEvent::plain_tool_call("t1", "Read a.rs")
    );
    assert_eq!(
        next(&mut live).await,
        SessionEvent::ToolCall {
            tool_call_id: "t2".into(),
            title: "Edit a.rs".into(),
            kind: Some(crate::session::ToolKind::Edit),
            target: Some("a.rs".into()),
            input: None,
            diff: Some(crate::session::ToolDiff {
                path: "a.rs".into(),
                old_text: Some("a".into()),
                new_text: "b".into(),
            }),
            todos: None,
            picture: None,
            truncated: false,
        }
    );
    assert_eq!(next(&mut live).await, done());
}

#[tokio::test(start_paused = true)]
async fn script_steps_carry_todos() {
    use crate::session::{TodoOp, ToolTodos};
    let read = || ToolTodos {
        op: TodoOp::Read,
        items: vec![],
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(
        &path,
        &json!({
            "history": {ID1: {"items": [
                {"type": "tool", "title": "TaskList", "ok": true, "kind": "todos",
                 "todos": {"op": "read", "items": []}}
            ]}},
            "live": {"prompts": [{"steps": [
                {"type": "tool_call", "data": {
                    "toolCallId": "t1", "title": "TaskList", "kind": "todos",
                    "todos": {"op": "read", "items": []}
                }},
                {"type": "turn_ended", "data": {"reason": "done"}}
            ]}]}
        }),
    );
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());

    // A history item keeps its todos.
    let items = driver
        .history(ctx(&env), ID1, dir.path())
        .await
        .unwrap()
        .items;
    assert!(matches!(
        &items[..],
        [Item::Tool { todos: Some(todos), .. }] if *todos == read()
    ));

    // A live step sends its todos.
    let mut live = ready(&driver, &env, dir.path()).await;
    live.prompt(&Prompt::from("go")).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    assert!(matches!(
        next(&mut live).await,
        SessionEvent::ToolCall { todos: Some(todos), .. } if todos == read()
    ));
    assert_eq!(next(&mut live).await, done());
}

#[tokio::test]
async fn script_sends_background_and_reply_arrived() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let background = json!({"type": "background", "data": {"items": [
        {"id": "br20o1b8d", "kind": "shell", "description": "Wait 30 seconds then print done", "startedAt": 1796973435030_i64},
        {"id": "a5200ea2cec6ebb4c", "kind": "subagent", "description": "wait", "startedAt": 1796973435260_i64},
        {"id": "7b971670", "kind": "scheduled", "description": "reply woke", "startedAt": null}
    ]}});
    write(
        &path,
        &json!({"live": {
            "start": {"events": [{"type": "background", "data": {"items": []}}]},
            "prompts": [{"steps": [background, {"type": "reply_arrived", "data": {}}]}]
        }}),
    );
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    let mut live = ready(&driver, &env, dir.path()).await;
    assert_eq!(
        next(&mut live).await,
        SessionEvent::Background { items: vec![] }
    );
    live.prompt(&Prompt::from("go")).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    let item = |id: &str, kind, description: &str, started_at| BackgroundItem {
        id: id.into(),
        kind,
        description: description.into(),
        started_at,
        stoppable: false,
    };
    assert_eq!(
        next(&mut live).await,
        SessionEvent::Background {
            items: vec![
                item(
                    "br20o1b8d",
                    BackgroundKind::Shell,
                    "Wait 30 seconds then print done",
                    Some(1796973435030),
                ),
                item(
                    "a5200ea2cec6ebb4c",
                    BackgroundKind::Subagent,
                    "wait",
                    Some(1796973435260),
                ),
                item("7b971670", BackgroundKind::Scheduled, "reply woke", None),
            ],
        }
    );
    assert_eq!(next(&mut live).await, SessionEvent::ReplyArrived {});
    quiet(&mut live).await;
}

fn compact(instruction: Option<&str>) -> crate::session::HubCommand {
    crate::session::HubCommand::Compact {
        instruction: instruction.map(String::from),
    }
}

fn compact_started() -> SessionEvent {
    SessionEvent::CompactStarted {
        trigger: crate::session::Trigger::Manual,
    }
}

fn compact_ended(ok: bool) -> SessionEvent {
    SessionEvent::CompactEnded { ok }
}

#[tokio::test(start_paused = true)]
async fn script_command_follows_the_first_matching_rule() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let log = dir.path().join("calls.jsonl");

    // No rule: the whole compaction, done.
    write(&path, &json!({"log": log}));
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());
    let mut live = ready(&driver, &env, dir.path()).await;
    let id = live.agent_session_id().to_string();
    live.run_command(&compact(None)).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    assert_eq!(next(&mut live).await, compact_started());
    assert_eq!(next(&mut live).await, compact_ended(true));
    assert_eq!(next(&mut live).await, done());
    quiet(&mut live).await;

    // The first rule whose match is in the text, or with no match.
    write(
        &path,
        &json!({"log": log, "live": {"commands": [
            {"match": "keep", "steps": [
                {"delayMs": 50},
                {"type": "compact_ended", "data": {"ok": false}},
                {"type": "turn_ended", "data": {"reason": "done"}}
            ]},
            {"match": "keep", "steps": [text_step("second rule")]},
            {"steps": [text_step("any")]}
        ]}}),
    );
    live.run_command(&compact(Some("keep x"))).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    assert_eq!(next(&mut live).await, compact_started());
    let before = tokio::time::Instant::now();
    assert_eq!(next(&mut live).await, compact_ended(false));
    assert!(before.elapsed() >= Duration::from_millis(50));
    assert_eq!(next(&mut live).await, done());
    quiet(&mut live).await;

    live.run_command(&compact(None)).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    assert_eq!(next(&mut live).await, compact_started());
    assert_eq!(next(&mut live).await, text("m1", "any"));
    quiet(&mut live).await;

    let commands: Vec<_> = driver
        .calls()
        .into_iter()
        .filter(|call| matches!(call, ScriptCall::Command { .. }))
        .collect();
    let call = |args: Option<&str>| ScriptCall::Command {
        agent_session_id: id.clone(),
        name: "compact".into(),
        args: args.map(String::from),
    };
    assert_eq!(commands, [call(None), call(Some("keep x")), call(None)]);
    assert_eq!(
        log_lines(&log)[1..],
        [
            json!({"call": "command", "agentSessionId": id, "name": "compact", "args": null}),
            json!({"call": "command", "agentSessionId": id, "name": "compact", "args": "keep x"}),
            json!({"call": "command", "agentSessionId": id, "name": "compact", "args": null}),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn script_command_can_be_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(
        &path,
        &json!({"live": {"commands": [
            {"match": "refuse", "error": {"kind": "rejected", "message": "no"}}
        ]}}),
    );
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());
    let mut live = ready(&driver, &env, dir.path()).await;
    let id = live.agent_session_id().to_string();
    assert_eq!(
        live.run_command(&compact(Some("refuse"))).await,
        Err(DriverError::Rejected("no".into()))
    );
    quiet(&mut live).await;
    assert!(driver.calls().contains(&ScriptCall::Command {
        agent_session_id: id,
        name: "compact".into(),
        args: Some("refuse".into()),
    }));

    // A script that cannot be read: a protocol error, and no event.
    std::fs::write(&path, "not json").unwrap();
    assert!(matches!(
        live.run_command(&compact(None)).await,
        Err(DriverError::Protocol(m)) if m.starts_with("script: ")
    ));
    quiet(&mut live).await;

    // Once `exited` was handed out: exited.
    write(&path, &json!({}));
    live.kill();
    assert!(matches!(next(&mut live).await, SessionEvent::Exited { .. }));
    assert_eq!(
        live.run_command(&compact(None)).await,
        Err(DriverError::Exited)
    );
}

#[tokio::test(start_paused = true)]
async fn script_command_can_be_interrupted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(
        &path,
        &json!({"live": {"commands": [{"steps": [
            {"delayMs": 3_600_000},
            {"type": "compact_ended", "data": {"ok": true}},
            {"type": "turn_ended", "data": {"reason": "done"}}
        ]}]}}),
    );
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    let mut live = ready(&driver, &env, dir.path()).await;
    live.run_command(&compact(None)).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    assert_eq!(next(&mut live).await, compact_started());
    let reply = live.interrupt().await.unwrap();
    assert_eq!(
        next(&mut live).await,
        SessionEvent::TurnEnded(TurnEnd::Interrupted)
    );
    assert_eq!(reply.await, Ok(Ok(())));
    quiet(&mut live).await;
}

/// The stops of one piece of background work `driver` recorded, by task id.
fn stopped_tasks(driver: &ScriptDriver) -> Vec<String> {
    driver
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            ScriptCall::StopTask { task_id, .. } => Some(task_id),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn script_stop_task_follows_the_first_matching_rule() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(
        &path,
        &json!({"live": {"stopTask": [
            {"match": "b1", "reply": "reject", "message": "busy"},
            {"steps": [text_step("stopped")]}
        ]}}),
    );
    let driver = ScriptDriver::new(path.clone());
    let env = env(dir.path());
    let mut live = ready(&driver, &env, dir.path()).await;
    let id = live.agent_session_id().to_string();

    // `match` is in the task id: refused; the steps of the next rule are not put.
    let mut rx = live.stop_task("xb1y").await.unwrap();
    assert!(rx.try_recv().is_err(), "replied before next_event");
    quiet(&mut live).await;
    assert_eq!(rx.try_recv(), Ok(Err(DriverError::Rejected("busy".into()))));

    // The rule with no `match`: ok, then its steps.
    let mut rx = live.stop_task("c2").await.unwrap();
    assert!(rx.try_recv().is_err(), "replied before next_event");
    assert_eq!(next(&mut live).await, text("m1", "stopped"));
    assert_eq!(rx.try_recv(), Ok(Ok(())));
    quiet(&mut live).await;

    // No `stopTask`: ok, and no event.
    write(&path, &json!({}));
    let mut rx = live.stop_task("b1").await.unwrap();
    quiet(&mut live).await;
    assert_eq!(rx.try_recv(), Ok(Ok(())));

    assert_eq!(stopped_tasks(&driver), ["xb1y", "c2", "b1"]);
    assert!(driver.calls().contains(&ScriptCall::StopTask {
        agent_session_id: id,
        task_id: "b1".into(),
    }));

    // A script that cannot be read: a protocol error, and no event.
    std::fs::write(&path, "not json").unwrap();
    assert!(matches!(
        live.stop_task("b1").await,
        Err(DriverError::Protocol(m)) if m.starts_with("script: ")
    ));
    quiet(&mut live).await;
}

#[tokio::test(start_paused = true)]
async fn script_stop_task_replies_then_steps() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(
        &path,
        &json!({"live": {"stopTask": [
            {"reply": "ok", "delayMs": 200, "steps": [text_step("stopped")]}
        ]}}),
    );
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    let mut live = ready(&driver, &env, dir.path()).await;
    let start = tokio::time::Instant::now();
    let mut rx = live.stop_task("b1").await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(199), live.next_event())
            .await
            .is_err()
    );
    assert!(rx.try_recv().is_err(), "replied before its delay");
    assert_eq!(next(&mut live).await, text("m1", "stopped"));
    assert!(start.elapsed() >= Duration::from_millis(200));
    assert_eq!(rx.try_recv(), Ok(Ok(())));
}

#[tokio::test]
async fn script_stop_task_can_hang() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(&path, &json!({"live": {"stopTask": [{"reply": "hang"}]}}));
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    let mut live = ready(&driver, &env, dir.path()).await;
    let mut rx = live.stop_task("b1").await.unwrap();
    quiet(&mut live).await;
    assert_eq!(
        rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    );
    // kill drops the sender at once.
    live.kill();
    assert!(rx.await.is_err(), "the sender was dropped");
    assert!(matches!(next(&mut live).await, SessionEvent::Exited { .. }));
    assert!(matches!(
        live.stop_task("b1").await,
        Err(DriverError::Exited)
    ));
}

#[tokio::test(start_paused = true)]
async fn script_stop_task_leaves_the_turn() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    write(
        &path,
        &json!({"live": {"prompts": [{"steps": [
            text_step("a"),
            {"delayMs": 1000},
            {"type": "turn_ended", "data": {"reason": "done"}}
        ]}]}}),
    );
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    let mut live = ready(&driver, &env, dir.path()).await;
    live.prompt(&Prompt::from("go")).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    assert_eq!(next(&mut live).await, text("m1", "a"));
    let mut rx = live.stop_task("b1").await.unwrap();
    // The steps not handed out stay, and the turn ends as it would have.
    assert_eq!(next(&mut live).await, done());
    assert!(rx.try_recv().is_err(), "replied before the steps before it");
    quiet(&mut live).await;
    assert_eq!(rx.try_recv(), Ok(Ok(())));
}

#[tokio::test]
async fn script_sends_picture_cards() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let id = "3b9e6c1d2a4f40b8a1c3e5f7091b2d4e";
    let shown = format!("Shown in the conversation as picture {id}.");
    write(
        &path,
        &json!({"live": {"prompts": [{"steps": [
            {"type": "tool_call", "data": {"toolCallId": "p1", "title": "Flow", "kind": "picture", "target": "Flow", "picture": {"path": "C:\\d\\flow.html", "title": "Flow"}}},
            {"type": "tool_result", "data": {"toolCallId": "p1", "ok": true, "output": shown, "picture": {"id": id}}},
            {"type": "turn_ended", "data": {"reason": "done"}}
        ]}]}}),
    );
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    let mut live = ready(&driver, &env, dir.path()).await;
    live.prompt(&Prompt::from("draw")).await.unwrap();
    assert_eq!(next(&mut live).await, SessionEvent::TurnStarted {});
    assert_eq!(
        next(&mut live).await,
        SessionEvent::ToolCall {
            tool_call_id: "p1".into(),
            title: "Flow".into(),
            kind: Some(ToolKind::Picture),
            target: Some("Flow".into()),
            input: None,
            diff: None,
            todos: None,
            picture: Some(Box::new(PictureCall {
                path: "C:\\d\\flow.html".into(),
                title: Some("Flow".into()),
            })),
            truncated: false,
        }
    );
    assert_eq!(
        next(&mut live).await,
        SessionEvent::ToolResult {
            tool_call_id: "p1".into(),
            ok: true,
            output: Some(shown),
            diff: None,
            title: None,
            kind: None,
            target: None,
            todos: None,
            picture: Some(Box::new(PictureShown { id: id.into() })),
            truncated: false,
        }
    );
    assert_eq!(next(&mut live).await, done());
}

#[tokio::test]
async fn script_logs_the_agent_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let log = dir.path().join("calls.jsonl");
    write(&path, &json!({"log": log}));
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    let cwd = dir.path().join("work");
    let key = format!("9f2c{}", "0".repeat(60));
    let guide_file = dir.path().join("agent-guides").join("S1.md");
    let draft = dir.path().join("drafts").join("S1");
    let mcp = AgentMcpSpec {
        mcp_url: "http://127.0.0.1:7801/mcp".into(),
        key: key.clone(),
        guide_text: "# Alweice Hub\n\nline two\n".into(),
        guide_file: guide_file.clone(),
        extra_dirs: vec![draft.clone()],
        auto_allow: vec!["render_html".into()],
        allow_all: true,
    };
    let with = StartSpec {
        agent_mcp: Some(mcp.clone()),
        ..spec(&cwd, None)
    };
    start(&driver, &env, with).await.kill();
    start(&driver, &env, spec(&cwd, None)).await.kill();

    let starts: Vec<_> = log_lines(&log)
        .into_iter()
        .filter(|line| line["call"] == "start")
        .collect();
    assert_eq!(
        starts,
        [
            json!({"call": "start", "cwd": cwd, "resume": null, "dir": null, "agentMcp": {
                "mcpUrl": "http://127.0.0.1:7801/mcp",
                "key": key,
                "guideFile": guide_file,
                "extraDirs": [draft],
                "autoAllow": ["render_html"],
                "allowAll": true,
            }}),
            // Without one, the line is as it always was.
            json!({"call": "start", "cwd": cwd, "resume": null, "dir": null}),
        ]
    );
    assert_eq!(
        driver.calls()[0],
        ScriptCall::Start {
            cwd: cwd.clone(),
            resume: None,
            dir: None,
            agent_mcp: Some(ScriptMcp::from(&mcp)),
            plugins: None,
        }
    );
}

#[tokio::test]
async fn script_logs_the_plugin_switches() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.json");
    let log = dir.path().join("calls.jsonl");
    write(&path, &json!({"log": log}));
    let driver = ScriptDriver::new(path);
    let env = env(dir.path());
    let cwd = dir.path().join("work");
    let folders = dir.path().join("plugins").join("projects");
    let plugins = PluginSwitches {
        market: "alweice-hub-1a2b".into(),
        hub: "01JHUB".into(),
        folders: folders.clone(),
        switches: [("jira".to_string(), false), ("jenkins".to_string(), true)].into(),
    };
    let with = StartSpec {
        plugins: Some(plugins.clone()),
        ..spec(&cwd, None)
    };
    start(&driver, &env, with).await.kill();
    start(&driver, &env, spec(&cwd, None)).await.kill();

    let starts: Vec<_> = log_lines(&log)
        .into_iter()
        .filter(|line| line["call"] == "start")
        .collect();
    assert_eq!(
        starts,
        [
            json!({"call": "start", "cwd": cwd, "resume": null, "dir": null, "plugins": {
                "market": "alweice-hub-1a2b",
                "hub": "01JHUB",
                "folders": folders,
                "switches": {"jenkins": true, "jira": false},
            }}),
            json!({"call": "start", "cwd": cwd, "resume": null, "dir": null}),
        ]
    );
    assert_eq!(
        driver.calls()[0],
        ScriptCall::Start {
            cwd: cwd.clone(),
            resume: None,
            dir: None,
            agent_mcp: None,
            plugins: Some(Box::new(ScriptPlugins::from(&plugins))),
        }
    );
}

#[test]
fn agent_mcp_spec_debug_hides_the_key() {
    let mcp = AgentMcpSpec {
        mcp_url: "http://127.0.0.1:7801/mcp".into(),
        key: "secret-key-9f2c".into(),
        guide_text: String::new(),
        guide_file: PathBuf::from("g.md"),
        extra_dirs: Vec::new(),
        auto_allow: Vec::new(),
        allow_all: false,
    };
    let shown = format!(
        "{:?}",
        StartSpec {
            cwd: PathBuf::from("w"),
            resume: None,
            agent_mcp: Some(mcp),
            plugins: None,
            variables: Variables::default(),
        }
    );
    assert!(!shown.contains("secret-key-9f2c"), "{shown}");
    assert!(shown.contains("<redacted>"), "{shown}");
}

fn taken(id: &str, mid_turn: bool) -> SessionEvent {
    SessionEvent::PromptTaken {
        prompt_id: id.into(),
        mid_turn,
    }
}

fn dropped(id: &str) -> SessionEvent {
    SessionEvent::PromptDropped {
        prompt_id: id.into(),
        reason: None,
    }
}

fn deferred(id: &str) -> SessionEvent {
    SessionEvent::PromptDeferred {
        prompt_id: id.into(),
    }
}

fn started() -> SessionEvent {
    SessionEvent::TurnStarted {}
}

fn done_step() -> serde_json::Value {
    json!({"type": "turn_ended", "data": {"reason": "done"}})
}

/// A turn that works for a second, says `late` and ends.
fn working() -> serde_json::Value {
    json!([{"match": "go", "steps": [{"delayMs": 1000}, text_step("late"), done_step()]}])
}

/// A session of a script with `live`, in the folder it keeps.
struct Played {
    dir: tempfile::TempDir,
    driver: ScriptDriver,
    live: Box<dyn LiveSession>,
}

impl Played {
    async fn new(live: serde_json::Value) -> Played {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("script.json");
        write(
            &path,
            &json!({"log": dir.path().join("calls.jsonl"), "live": live}),
        );
        let driver = ScriptDriver::new(path);
        let live = ready(&driver, &env(dir.path()), dir.path()).await;
        Played { dir, driver, live }
    }

    async fn go(&mut self) {
        self.live.prompt(&Prompt::from("go")).await.unwrap();
        assert_eq!(self.next().await, started());
    }

    async fn add(&mut self, id: &str) {
        self.live.add_prompt(id, &Prompt::from(id)).await.unwrap();
    }

    async fn next(&mut self) -> SessionEvent {
        next(&mut self.live).await
    }

    async fn expect(&mut self, events: &[SessionEvent]) {
        for event in events {
            assert_eq!(self.next().await, *event);
        }
    }

    async fn quiet(&mut self) {
        quiet(&mut self.live).await;
    }
}

fn since(begin: tokio::time::Instant) -> u128 {
    begin.elapsed().as_millis()
}

#[tokio::test(start_paused = true)]
async fn script_add_prompt_is_read_after_the_step() {
    let mut p = Played::new(json!({"prompts": working()})).await;
    p.go().await;
    let begin = tokio::time::Instant::now();
    p.quiet().await;
    p.add("p2").await;
    p.expect(&[taken("p2", true)]).await;
    assert_eq!(since(begin), 1000);
    p.expect(&[text("m1", "late"), done()]).await;
    p.quiet().await;

    // Before `turn_started` is handed out the prompt is already in the turn; with nothing being
    // waited for it is read at once, and its steps come before the rest of the turn.
    let mut p = Played::new(json!({
        "prompts": [{"steps": [text_step("a"), done_step()]}],
        "addPrompts": [{"match": "p2", "steps": [text_step("b")]}]
    }))
    .await;
    p.live.prompt(&Prompt::from("go")).await.unwrap();
    p.add("p2").await;
    p.expect(&[
        started(),
        taken("p2", true),
        text("m1", "b"),
        text("m1", "a"),
        done(),
    ])
    .await;
    p.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn script_add_prompt_keeps_the_order() {
    let mut p = Played::new(json!({
        "prompts": working(),
        "addPrompts": [{"match": "p1", "steps": [text_step("one"), {"delayMs": 500}]}]
    }))
    .await;
    p.go().await;
    p.quiet().await;
    for id in ["p1", "p2", "p3"] {
        p.add(id).await;
    }
    p.expect(&[
        taken("p1", true),
        text("m1", "one"),
        taken("p2", true),
        taken("p3", true),
        text("m1", "late"),
        done(),
    ])
    .await;
    p.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn script_add_prompt_waits_for_an_answer() {
    let mut p = Played::new(json!({
        "prompts": [{"steps": [request_step(&permission("q1"))]}],
        "answers": [{"steps": [done_step()]}]
    }))
    .await;
    p.go().await;
    p.expect(&[SessionEvent::Request(permission("q1"))]).await;
    p.add("p2").await;
    p.quiet().await;
    p.live.answer("q1", pick("allow")).await.unwrap();
    assert!(matches!(
        p.next().await,
        SessionEvent::RequestClosed {
            outcome: RequestOutcome::Answered,
            ..
        }
    ));
    p.expect(&[taken("p2", true), done()]).await;
    p.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn script_add_prompt_waits_for_a_compaction() {
    let mut p = Played::new(json!({"commands": [{"steps": [
        {"delayMs": 1000},
        {"type": "compact_ended", "data": {"ok": true}},
        done_step()
    ]}]}))
    .await;
    p.live.run_command(&compact(None)).await.unwrap();
    p.add("p1").await;
    p.expect(&[started(), compact_started()]).await;
    p.quiet().await;
    p.add("p2").await;
    p.expect(&[
        compact_ended(true),
        taken("p1", true),
        taken("p2", true),
        done(),
    ])
    .await;
    p.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn script_add_prompt_read_modes() {
    for delay in [0, 1000] {
        let mut p = Played::new(json!({
            "prompts": working(),
            "addPrompts": [{"read": "turn", "turnDelayMs": delay}]
        }))
        .await;
        p.go().await;
        p.add("p2").await;
        p.expect(&[text("m1", "late"), done()]).await;
        let begin = tokio::time::Instant::now();
        p.expect(&[started()]).await;
        assert_eq!(since(begin), u128::from(delay as u32));
        p.expect(&[taken("p2", false), done()]).await;
        p.quiet().await;
    }

    let mut p = Played::new(json!({
        "prompts": working(),
        "addPrompts": [{"read": "never"}]
    }))
    .await;
    p.go().await;
    p.add("p2").await;
    p.expect(&[text("m1", "late"), done()]).await;
    p.quiet().await;

    // No turn: a new one, played by the rule.
    let mut p = Played::new(json!({
        "addPrompts": [{"match": "p2", "steps": [text_step("b"), done_step()]}]
    }))
    .await;
    p.add("p1").await;
    p.expect(&[started(), taken("p1", false), done()]).await;
    p.quiet().await;
    p.add("p2").await;
    p.expect(&[started(), taken("p2", false), text("m1", "b"), done()])
        .await;
    p.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn script_add_prompt_unread_at_the_end_starts_a_turn() {
    let mut p = Played::new(json!({"prompts": [{"steps": [
        request_step(&permission("q1")),
        {"delayMs": 1000},
        done_step()
    ]}]}))
    .await;
    p.go().await;
    p.expect(&[SessionEvent::Request(permission("q1"))]).await;
    p.add("p2").await;
    p.expect(&[done(), started(), taken("p2", false), done()])
        .await;
    p.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn script_add_prompt_can_be_refused() {
    let mut p = Played::new(json!({
        "prompts": working(),
        "addPrompts": [{"match": "p2", "error": {"kind": "rejected", "message": "no"}}]
    }))
    .await;
    p.go().await;
    assert_eq!(
        p.live.add_prompt("p2", &Prompt::from("p2")).await,
        Err(DriverError::Rejected("no".into()))
    );
    p.expect(&[text("m1", "late"), done()]).await;
    p.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn script_send_now() {
    for force in [false, true] {
        let key = if force { "forceSendNow" } else { "sendNow" };
        let asking = |send_now: serde_json::Value| {
            json!({
                "start": {"canSendNow": true},
                "prompts": [
                    {"match": "ask", "steps": [request_step(&permission("q1"))]},
                    {"steps": [{"delayMs": 5000}, text_step("late"), done_step()]}
                ],
                "addPrompts": [{"match": "p2", "read": "turn"}, {"match": "p3", "read": "never"}],
                key: send_now
            })
        };
        async fn asked(live: serde_json::Value) -> Played {
            let mut p = Played::new(live).await;
            p.live.prompt(&Prompt::from("ask")).await.unwrap();
            p.expect(&[started(), SessionEvent::Request(permission("q1"))])
                .await;
            for id in ["p1", "p2", "p3"] {
                p.add(id).await;
            }
            p.quiet().await;
            p
        }

        // Nothing unread: answered already, and the request stays open.
        let mut p = Played::new(asking(json!({"reply": "hang"}))).await;
        assert!(p.live.can_send_now());
        p.live.prompt(&Prompt::from("ask")).await.unwrap();
        p.expect(&[started(), SessionEvent::Request(permission("q1"))])
            .await;
        let mut rx = p.live.send_now(force).await.unwrap();
        assert_eq!(rx.try_recv(), Ok(Ok(())));
        p.quiet().await;

        // ok: the request is cancelled, then the wait, then everything is read, then the answer.
        let mut p = asked(asking(json!({"delayMs": 1500}))).await;
        let begin = tokio::time::Instant::now();
        let mut rx = p.live.send_now(force).await.unwrap();
        p.expect(&[cancelled("q1")]).await;
        assert_eq!(since(begin), 0);
        p.expect(&[taken("p1", true)]).await;
        assert_eq!(since(begin), 1500);
        p.expect(&[taken("p2", true), taken("p3", true)]).await;
        assert!(rx.try_recv().is_err());
        if force {
            p.expect(&[done()]).await;
        }
        p.quiet().await;
        assert_eq!(rx.try_recv(), Ok(Ok(())));

        // ok without reading: the request is cancelled all the same.
        let mut p = asked(asking(json!({"delayMs": 1500, "read": false}))).await;
        let mut rx = p.live.send_now(force).await.unwrap();
        p.expect(&[cancelled("q1")]).await;
        let got = tokio::time::timeout(Duration::from_millis(1400), p.live.next_event()).await;
        assert!(got.is_err(), "unexpected {got:?}");
        assert!(rx.try_recv().is_err());
        p.quiet().await;
        assert_eq!(rx.try_recv(), Ok(Ok(())));
        p.quiet().await;

        // reject and hang change nothing.
        for reply in ["reject", "hang"] {
            let mut p = asked(asking(
                json!({"reply": reply, "message": "busy", "delayMs": 1500}),
            ))
            .await;
            let mut rx = p.live.send_now(force).await.unwrap();
            let got = tokio::time::timeout(Duration::from_millis(1400), p.live.next_event()).await;
            assert!(got.is_err(), "unexpected {got:?}");
            assert!(rx.try_recv().is_err());
            p.quiet().await;
            if reply == "reject" {
                assert_eq!(rx.try_recv(), Ok(Err(DriverError::Rejected("busy".into()))));
            } else {
                assert!(matches!(
                    rx.try_recv(),
                    Err(tokio::sync::oneshot::error::TryRecvError::Empty)
                ));
            }
            p.live.answer("q1", pick("allow")).await.unwrap();
            assert!(matches!(
                p.next().await,
                SessionEvent::RequestClosed {
                    outcome: RequestOutcome::Answered,
                    ..
                }
            ));
            p.expect(&[taken("p1", true)]).await;
            p.quiet().await;
        }

        // While a step is waited for: that wait is over when the prompts are read, and goes on
        // when they are not.
        for read in [true, false] {
            let mut p = Played::new(asking(json!({
                "delayMs": 1500, "read": read, "steps": [text_step("forced"), done_step()]
            })))
            .await;
            p.go().await;
            let begin = tokio::time::Instant::now();
            p.quiet().await;
            p.add("p1").await;
            let mut rx = p.live.send_now(force).await.unwrap();
            p.expect(&[taken("p1", true)]).await;
            assert_eq!(since(begin), if read { 1600 } else { 5000 });
            let last = if force && read { "forced" } else { "late" };
            p.expect(&[text("m1", last), done()]).await;
            assert_eq!(rx.try_recv(), Ok(Ok(())));
            p.quiet().await;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn script_add_prompt_between_turns() {
    let script = json!({
        "prompts": working(),
        "addPrompts": [
            {"match": "p2", "read": "turn", "turnDelayMs": 1000,
             "steps": [text_step("two"), done_step()]},
            {"match": "p4", "read": "turn", "steps": [text_step("four"), done_step()]}
        ]
    });
    let mut p = Played::new(script.clone()).await;
    p.go().await;
    p.add("p2").await;
    p.expect(&[text("m1", "late"), done()]).await;
    let begin = tokio::time::Instant::now();
    p.quiet().await;
    p.add("p3").await;
    p.add("p4").await;
    p.expect(&[started()]).await;
    assert_eq!(since(begin), 1000);
    // One turn, ended by the steps of the prompt that started it.
    p.expect(&[
        taken("p2", false),
        taken("p3", true),
        taken("p4", true),
        text("m1", "four"),
        text("m1", "two"),
        done(),
    ])
    .await;
    p.quiet().await;

    // send_now does not wait for the rest of the time between the turns.
    let mut p = Played::new(script).await;
    p.go().await;
    p.add("p2").await;
    p.expect(&[text("m1", "late"), done()]).await;
    let begin = tokio::time::Instant::now();
    p.quiet().await;
    p.add("p3").await;
    let mut rx = p.live.send_now(false).await.unwrap();
    p.expect(&[started(), taken("p2", false), taken("p3", true)])
        .await;
    assert_eq!(since(begin), 100);
    p.expect(&[text("m1", "two"), done()]).await;
    assert_eq!(rx.try_recv(), Ok(Ok(())));
    p.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn script_send_now_forced_while_waiting() {
    let mut p = Played::new(json!({
        "prompts": working(),
        "sendNow": {"delayMs": 3000},
        "forceSendNow": {"delayMs": 500}
    }))
    .await;
    p.go().await;
    p.quiet().await;
    p.add("p1").await;
    p.add("p2").await;
    let mut first = p.live.send_now(false).await.unwrap();
    p.quiet().await;
    assert!(first.try_recv().is_err());
    let begin = tokio::time::Instant::now();
    let mut second = p.live.send_now(true).await.unwrap();
    p.quiet().await;
    assert_eq!(first.try_recv(), Ok(Ok(())));
    p.expect(&[taken("p1", true), taken("p2", true), done()])
        .await;
    assert_eq!(since(begin), 500);
    assert_eq!(second.try_recv(), Ok(Ok(())));
    p.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn script_interrupt_and_unread() {
    let script = |interrupt: serde_json::Value| {
        json!({
            "prompts": working(),
            "addPrompts": [{"match": "p2", "read": "turn"}, {"match": "p3", "read": "never"}],
            "interrupt": interrupt
        })
    };
    async fn waiting(live: serde_json::Value) -> Played {
        let mut p = Played::new(live).await;
        p.go().await;
        p.quiet().await;
        for id in ["p1", "p2", "p3"] {
            p.add(id).await;
        }
        p
    }
    let interrupted = SessionEvent::TurnEnded(TurnEnd::Interrupted);

    // drop, before the steps of the interrupt. A prompt added after the stop is for a new turn.
    let mut p = waiting(script(json!({"steps": [text_step("stopped")]}))).await;
    let rx = p.live.interrupt().await.unwrap();
    p.add("p4").await;
    p.expect(&[
        dropped("p1"),
        dropped("p2"),
        dropped("p3"),
        text("m1", "stopped"),
        interrupted.clone(),
        started(),
        taken("p4", false),
        done(),
    ])
    .await;
    p.quiet().await;
    assert_eq!(rx.await, Ok(Ok(())));

    // A prompt due to be read already, with its event not handed out, is dropped as well.
    let mut p = waiting(script(json!({}))).await;
    p.expect(&[taken("p1", true)]).await;
    p.add("p4").await;
    drop(p.live.interrupt().await.unwrap());
    p.expect(&[
        dropped("p2"),
        dropped("p3"),
        dropped("p4"),
        interrupted.clone(),
    ])
    .await;
    p.quiet().await;

    // defer: read with the next prompt, not with a compaction.
    let mut p = waiting(script(json!({"unread": "defer"}))).await;
    drop(p.live.interrupt().await.unwrap());
    p.expect(&[
        deferred("p1"),
        deferred("p2"),
        deferred("p3"),
        interrupted.clone(),
    ])
    .await;
    p.quiet().await;
    p.live.run_command(&compact(None)).await.unwrap();
    p.expect(&[started(), compact_started(), compact_ended(true), done()])
        .await;
    p.go().await;
    p.expect(&[taken("p1", false), taken("p2", false), taken("p3", false)])
        .await;
    p.expect(&[text("m1", "late"), done()]).await;
    p.go().await;
    p.expect(&[text("m1", "late"), done()]).await;

    // Refused: they stay unread.
    let mut p = waiting(script(json!({"reply": "reject", "message": "busy"}))).await;
    let rx = p.live.interrupt().await.unwrap();
    p.expect(&[
        taken("p1", true),
        text("m1", "late"),
        done(),
        started(),
        taken("p2", false),
        done(),
    ])
    .await;
    p.quiet().await;
    assert_eq!(rx.await, Ok(Err(DriverError::Rejected("busy".into()))));

    // A prompt a step of the script dropped is no longer unread.
    let mut p = Played::new(json!({"prompts": [{"steps": [
        {"delayMs": 1000},
        {"type": "prompt_dropped", "data": {"promptId": "p2", "reason": "no"}},
        done_step()
    ]}], "addPrompts": [{"read": "turn"}]}))
    .await;
    p.go().await;
    p.add("p2").await;
    p.expect(&[
        SessionEvent::PromptDropped {
            prompt_id: "p2".into(),
            reason: Some("no".into()),
        },
        done(),
    ])
    .await;
    p.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn script_logs_mid_turn_calls() {
    let mut p = Played::new(json!({})).await;
    assert!(!p.live.can_send_now());
    let id = p.live.agent_session_id().to_string();
    p.live.add_prompt("p2", &Prompt::from("hi")).await.unwrap();
    drop(p.live.send_now(false).await.unwrap());
    drop(p.live.send_now(true).await.unwrap());
    assert_eq!(
        log_lines(&p.dir.path().join("calls.jsonl"))[1..],
        [
            json!({"call": "add_prompt", "agentSessionId": id, "promptId": "p2", "text": "hi"}),
            json!({"call": "send_now", "agentSessionId": id, "force": false}),
            json!({"call": "send_now", "agentSessionId": id, "force": true}),
        ]
    );
    assert_eq!(
        p.driver.calls()[1..],
        [
            ScriptCall::AddPrompt {
                agent_session_id: id.clone(),
                prompt_id: "p2".into(),
                text: "hi".into(),
                pictures: Vec::new(),
            },
            ScriptCall::SendNow {
                agent_session_id: id.clone(),
                force: false,
            },
            ScriptCall::SendNow {
                agent_session_id: id,
                force: true,
            },
        ]
    );

    // Once the session has ended there is nothing to give a prompt to.
    p.live.kill();
    while p.live.next_event().await.is_some() {}
    assert_eq!(
        p.live.add_prompt("p3", &Prompt::from("hi")).await,
        Err(DriverError::Exited)
    );
    assert!(matches!(
        p.live.send_now(false).await,
        Err(DriverError::Exited)
    ));
}

#[tokio::test(start_paused = true)]
async fn script_add_prompt_survives_being_cancelled() {
    let mut p = Played::new(json!({
        "prompts": working(),
        "addPrompts": [
            {"match": "p2", "steps": [{"delayMs": 100}, text_step("two")]},
            {"match": "p3", "read": "turn", "turnDelayMs": 100}
        ]
    }))
    .await;
    p.go().await;
    for id in ["p1", "p2", "p3"] {
        p.add(id).await;
    }
    let mut got = Vec::new();
    for _ in 0..200 {
        tokio::select! {
            biased;
            () = tokio::time::sleep(Duration::from_millis(10)) => {}
            event = p.live.next_event() => got.push(event.unwrap()),
        }
    }
    assert_eq!(
        got,
        [
            taken("p1", true),
            taken("p2", true),
            text("m1", "two"),
            text("m1", "late"),
            done(),
            started(),
            taken("p3", false),
            done(),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn script_add_prompt_before_a_turn_of_the_agents_own() {
    let script = |read: &str| {
        json!({
            "prompts": [{"steps": [
                done_step(),
                {"delayMs": 5000},
                {"type": "turn_started", "data": {}},
                text_step("own"),
                done_step()
            ]}],
            "addPrompts": [{"read": read}]
        })
    };
    for read in ["step", "turn", "never"] {
        let mut p = Played::new(script(read)).await;
        p.go().await;
        p.expect(&[done()]).await;
        let begin = tokio::time::Instant::now();
        p.quiet().await;
        p.add("p1").await;
        if read == "never" {
            p.quiet().await;
            drop(p.live.send_now(false).await.unwrap());
        }
        p.expect(&[started(), taken("p1", false), done()]).await;
        assert!(since(begin) <= 200);
        p.expect(&[started(), text("m1", "own"), done()]).await;
        assert_eq!(since(begin), 5000);
        p.quiet().await;
    }
}

#[tokio::test(start_paused = true)]
async fn script_send_now_closes_a_request_once() {
    let answered = SessionEvent::RequestClosed {
        request_id: "q1".into(),
        outcome: RequestOutcome::Answered,
        label: Some("Allow once".into()),
        by: None,
    };
    async fn asked() -> Played {
        let mut p = Played::new(json!({
            "prompts": [{"steps": [request_step(&permission("q1"))]}],
            "answers": [{"steps": [text_step("answered"), done_step()]}]
        }))
        .await;
        p.go().await;
        p.expect(&[SessionEvent::Request(permission("q1"))]).await;
        p.add("p1").await;
        p
    }

    // Answered just before.
    for force in [false, true] {
        let mut p = asked().await;
        p.live.answer("q1", pick("allow")).await.unwrap();
        drop(p.live.send_now(force).await.unwrap());
        p.expect(&[answered.clone(), taken("p1", true)]).await;
        if !force {
            p.expect(&[text("m1", "answered")]).await;
        }
        p.expect(&[done()]).await;
        p.quiet().await;
    }

    // Asked for twice; an answer then comes too late.
    let mut p = asked().await;
    drop(p.live.send_now(false).await.unwrap());
    drop(p.live.send_now(false).await.unwrap());
    assert!(matches!(
        p.live.answer("q1", pick("allow")).await,
        Err(DriverError::Protocol(_))
    ));
    p.expect(&[cancelled("q1"), taken("p1", true)]).await;
    p.quiet().await;

    // Interrupted just before.
    let mut p = asked().await;
    drop(p.live.interrupt().await.unwrap());
    p.add("p2").await;
    drop(p.live.send_now(false).await.unwrap());
    p.expect(&[
        cancelled("q1"),
        taken("p2", true),
        dropped("p1"),
        SessionEvent::TurnEnded(TurnEnd::Interrupted),
    ])
    .await;
    p.quiet().await;
}

#[tokio::test(start_paused = true)]
async fn script_add_prompt_turn_ends_once_after_a_request() {
    let mut p = Played::new(json!({
        "prompts": working(),
        "addPrompts": [
            {"match": "p2", "read": "turn", "steps": [request_step(&permission("q1"))]},
            {"match": "p3", "read": "turn", "steps": [text_step("three"), done_step()]},
            {"read": "turn", "steps": [text_step("one")]}
        ],
        "answers": [{"steps": [text_step("answered"), done_step()]}]
    }))
    .await;
    p.go().await;
    for id in ["p1", "p2", "p3"] {
        p.add(id).await;
    }
    p.expect(&[
        text("m1", "late"),
        done(),
        started(),
        taken("p1", false),
        taken("p2", true),
        SessionEvent::Request(permission("q1")),
        text("m1", "one"),
    ])
    .await;
    p.quiet().await;
    p.live.answer("q1", pick("allow")).await.unwrap();
    assert!(matches!(p.next().await, SessionEvent::RequestClosed { .. }));
    p.expect(&[
        taken("p3", true),
        text("m1", "three"),
        text("m1", "answered"),
        done(),
    ])
    .await;
    p.quiet().await;
}
