#![cfg(feature = "testing")]

//! Reading the tools of a service and calling one.

mod common;

use std::time::{Duration, Instant};

use common::*;
use hub_services::Reason;
use serde_json::{Value, json};

/// Signed in, with these limits.
fn signed_in(hooks: Hooks) -> (TestCore, FakeService) {
    let fake = FakeService::start();
    let (core, cookie) = start(Hooks {
        services: Some(vec![fake.service()]),
        ..hooks
    });
    fake.sign_in(&core, &cookie);
    wait_until_listed(&core);
    (core, fake)
}

/// Nobody waits long for a service that does not answer.
fn quick() -> Hooks {
    Hooks {
        call_limit: Some(Duration::from_secs(1)),
        ..Hooks::default()
    }
}

fn done() -> McpResult {
    McpResult {
        content: vec![json!({ "type": "text", "text": "done" })],
        is_error: false,
    }
}

fn unreachable<T>(reason: Reason) -> Result<T, ServiceError> {
    Err(ServiceError::Unreachable(reason))
}

#[test]
fn the_whole_list() {
    let (core, fake) = signed_in(Hooks::default());
    let tools: Vec<Value> = ["e", "b", "d", "a", "c"].map(tool).to_vec();
    fake.set_tools(tools.clone());
    for sse in [false, true] {
        fake.sse(sse);
        for (size, pages) in [(100, 1), (2, 3)] {
            fake.page_size(size);
            let before = fake.seen(Step::List).len();
            assert_eq!(
                read_tools(&core).unwrap(),
                tools,
                "sse {sse}, pages of {size}"
            );
            assert_eq!(fake.seen(Step::List).len() - before, pages);
        }
    }
}

#[test]
fn one_connection_for_many_calls() {
    let (core, fake) = signed_in(Hooks::default());
    let args = json!({ "issue": "A-1" });
    assert_eq!(call(&core, "getJiraIssue", args.clone()).unwrap(), done());
    call(&core, "other", json!({})).unwrap();

    let initialize = fake.seen(Step::Initialize);
    assert_eq!(initialize.len(), 1);
    let params = &initialize[0].body["params"];
    assert_eq!(params["protocolVersion"], "2025-06-18");
    assert_eq!(params["clientInfo"]["name"], "Alweice Hub");
    let initialized = fake.seen(Step::Initialized);
    assert_eq!(initialized.len(), 1);
    let calls = fake.seen(Step::Call);
    let session = initialized[0].header("mcp-session-id").unwrap();
    for seen in initialized.iter().chain(&calls) {
        assert_eq!(seen.header("mcp-protocol-version"), Some("2025-06-18"));
        assert_eq!(seen.header("mcp-session-id"), Some(session));
    }
    let calls = fake.calls();
    assert_eq!(
        (calls[0].tool.as_str(), &calls[0].args),
        ("getJiraIssue", &args)
    );
    assert_eq!(calls.len(), 2);
}

#[test]
fn answers_come_as_they_are() {
    let (core, fake) = signed_in(Hooks::default());
    let missing =
        "{\"error\":true,\"message\":\"Issue \\\"NOSUCH-999999\\\" not found\",\"statusCode\":404}";
    for (content, is_error) in [
        (json!([{ "type": "text", "text": "a\nb" }]), false),
        (
            json!([{ "type": "image", "data": "AAAA", "mimeType": "image/png" }]),
            false,
        ),
        (json!([{ "type": "text", "text": missing }]), true),
    ] {
        let result = json!({ "content": content, "isError": is_error });
        fake.answer_next(Step::Call, Reply::Result(result.clone()));
        let answer = call(&core, "x", json!({})).unwrap();
        assert_eq!(serde_json::to_value(answer).unwrap(), result);
    }
    let result = json!({ "structuredContent": { "a": [1] } });
    fake.answer_next(Step::Call, Reply::Result(result));
    let answer = call(&core, "x", json!({})).unwrap();
    assert_eq!(
        answer.content,
        [json!({ "type": "text", "text": "{\"a\":[1]}" })]
    );
}

#[test]
fn an_answer_that_is_too_large() {
    let (core, fake) = signed_in(Hooks::default());
    let empty = json!({ "content": [{ "type": "text", "text": "" }], "isError": false });
    let room = 921_600 - empty.to_string().len();
    let ask = |length: usize| {
        let mut result = empty.clone();
        result["content"][0]["text"] = json!("a".repeat(length));
        fake.answer_next(Step::Call, Reply::Result(result));
        call(&core, "x", json!({})).unwrap()
    };
    let fits = ask(room);
    assert_eq!(serde_json::to_vec(&fits).unwrap().len(), 921_600);
    assert!(!fits.is_error);
    // The second is also more than the Hub reads at all.
    for length in [room + 1, 9 * 1024 * 1024] {
        let answer = ask(length);
        assert!(answer.is_error);
        assert_eq!(answer.content[0]["text"], "The answer is too large.");
    }
}

#[test]
fn what_a_service_refuses() {
    let (core, fake) = signed_in(Hooks::default());
    let refused = |why: &str| Err(ServiceError::Refused(why.to_string()));
    for (reply, why) in [
        (Reply::RpcError("No such tool".to_string()), "No such tool"),
        (Reply::Status(403), "error 403"),
        (Reply::Status(422), "error 422"),
    ] {
        let before = fake.calls().len();
        fake.answer_next(Step::Call, reply);
        assert_eq!(call(&core, "x", json!({})), refused(why));
        assert_eq!(fake.calls().len(), before + 1);
    }
}

#[test]
fn what_was_surely_not_done() {
    let (mut core, fake) = signed_in(quick());
    core.restart();
    fake.answer_next(Step::Initialize, Reply::Status(500));
    assert_eq!(
        call(&core, "x", json!({})),
        unreachable(Reason::Status(500))
    );
    let other = json!({ "protocolVersion": "1999-01-01" });
    fake.answer_next(Step::Initialize, Reply::Result(other));
    assert_eq!(call(&core, "x", json!({})), unreachable(Reason::Version));
    let held = fake.hold(Step::Initialize);
    assert_eq!(call(&core, "x", json!({})), unreachable(Reason::Timeout));
    drop(held);

    let (core, closed) = signed_in(Hooks::default());
    closed.close();
    wait_until("the service to be gone", || {
        std::net::TcpStream::connect(("127.0.0.1", closed.port())).is_err()
    });
    assert_eq!(call(&core, "x", json!({})), unreachable(Reason::Failed));
    for fake in [fake, closed] {
        assert!(fake.calls().is_empty());
    }
}

#[test]
fn what_may_have_been_done() {
    let (core, fake) = signed_in(quick());
    for (at, reply) in [
        Reply::Status(502),
        Reply::Redirect(302),
        Reply::Drop,
        Reply::Garbled,
        Reply::Result(json!({ "neither": 1 })),
    ]
    .into_iter()
    .enumerate()
    {
        fake.answer_next(Step::Call, reply.clone());
        assert_eq!(
            call(&core, "x", json!({})),
            Err(ServiceError::Unknown),
            "{reply:?}"
        );
        assert_eq!(fake.calls().len(), at + 1, "{reply:?}");
    }
    let held = fake.hold(Step::Call);
    assert_eq!(call(&core, "x", json!({})), Err(ServiceError::Unknown));
    drop(held);
    assert_eq!(fake.calls().len(), 6);
    assert_eq!(fake.elsewhere(), 0);
}

#[test]
fn an_expired_connection_starts_again() {
    let (core, fake) = signed_in(Hooks::default());
    call(&core, "x", json!({})).unwrap();
    fake.answer_next(Step::Call, Reply::Status(404));
    assert_eq!(call(&core, "x", json!({})).unwrap(), done());
    assert_eq!(fake.seen(Step::Initialize).len(), 2);
    assert_eq!(fake.calls().len(), 3);

    fake.answer_next(Step::Call, Reply::Status(404));
    fake.answer_next(Step::Call, Reply::Status(404));
    let refused = Err(ServiceError::Refused("error 404".to_string()));
    assert_eq!(call(&core, "x", json!({})), refused);
    assert_eq!(fake.calls().len(), 5);
}

#[test]
fn not_connected() {
    let (core, _, fake) = start_with_jira();
    assert_eq!(call(&core, "x", json!({})), Err(ServiceError::NotConnected));
    assert_eq!(read_tools(&core), Err(ServiceError::NotConnected));
    assert!(fake.seen(Step::Initialize).is_empty() && fake.seen(Step::Probe).is_empty());
}

#[test]
fn a_call_follows_no_redirect() {
    let (mut core, fake) = signed_in(Hooks::default());
    let (connections, lists) = (
        fake.seen(Step::Initialize).len(),
        fake.seen(Step::List).len(),
    );
    core.restart();
    fake.answer_next(Step::Initialize, Reply::Redirect(307));
    assert_eq!(call(&core, "x", json!({})), unreachable(Reason::Redirect));
    assert_eq!(fake.seen(Step::Initialize).len(), connections + 1);
    assert!(fake.calls().is_empty());

    fake.answer_next(Step::List, Reply::Redirect(307));
    assert_eq!(read_tools(&core), unreachable(Reason::Redirect));
    assert_eq!(fake.seen(Step::List).len(), lists + 1);

    for (at, status) in [307, 308].into_iter().enumerate() {
        fake.answer_next(Step::Call, Reply::Redirect(status));
        assert_eq!(call(&core, "x", json!({})), unreachable(Reason::Redirect));
        assert_eq!(fake.calls().len(), at + 1);
    }
    assert_eq!(fake.elsewhere(), 0);
}

/// Renewing, connecting and calling each take a while.
#[test]
fn one_limit_for_everything() {
    let limit = Duration::from_secs(4);
    let fake = FakeService::start();
    // Too short to be used without renewing.
    fake.tokens_last(60);
    let (mut core, cookie) = start(Hooks {
        call_limit: Some(limit),
        ..with(&[fake.service()])
    });
    fake.sign_in(&core, &cookie);
    wait_until_listed(&core);
    // It forgets the connection.
    core.restart();
    let calls = fake.calls().len();
    let _never = fake.hold(Step::Call);
    std::thread::scope(|scope| {
        for step in [Step::Renew, Step::Initialize] {
            let held = fake.hold(step);
            scope.spawn(move || {
                held.reached();
                std::thread::sleep(limit / 4);
            });
        }
        let started = Instant::now();
        assert_eq!(call(&core, "x", json!({})), Err(ServiceError::Unknown));
        // With a limit of its own the call would end after 6 seconds.
        assert!(started.elapsed() < Duration::from_millis(5500));
    });
    assert_eq!(fake.calls().len(), calls + 1);
}

/// What an error is does not depend on how its body comes, nor on whether that ever ends.
#[test]
fn an_error_in_an_event_stream_goes_by_its_status() {
    let (core, fake) = signed_in(Hooks::default());
    let stream = |status, open| Reply::EventStream { status, open };
    for open in [false, true] {
        let connections = fake.seen(Step::Initialize).len();
        let calls = fake.calls().len();
        fake.answer_next(Step::Call, stream(404, open));
        assert_eq!(call(&core, "x", json!({})).unwrap(), done(), "open {open}");
        assert_eq!(fake.seen(Step::Initialize).len(), connections + 1);
        assert_eq!(fake.calls().len(), calls + 2);

        fake.answer_next(Step::Call, stream(403, open));
        let refused = ServiceError::Refused("error 403".to_string());
        assert_eq!(call(&core, "x", json!({})), Err(refused), "open {open}");
        fake.answer_next(Step::Call, stream(503, open));
        let answer = call(&core, "x", json!({}));
        assert_eq!(answer, Err(ServiceError::Unknown), "open {open}");
        fake.answer_next(Step::List, stream(503, open));
        assert_eq!(
            read_tools(&core),
            unreachable(Reason::Status(503)),
            "open {open}"
        );
        assert_eq!(fake.calls().len(), calls + 4);
    }
}
