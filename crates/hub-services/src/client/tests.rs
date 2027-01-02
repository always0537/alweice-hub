use std::time::Duration;

use hub_base::paths::PathRules;
use hub_base::testing::{Client, PASSWORD, PartCore, browser, sign_in};

use super::*;
use crate::testing::one_service::{OneService, end_sign_in, is_over, reached};
use crate::testing::{FakeService, Reply, Step, first_account, migrations, tool};
use crate::{Deps, Hooks, Service, ServiceState, ServicesState, assemble, rules};

type Core = PartCore<ServicesState, Hooks>;

const PULLS: &str = "/repositories/acme/web-app/pullrequests?pagelen=50";

fn start(service: Service, hooks: Hooks) -> (Core, String) {
    let hooks = Hooks {
        services: Some(vec![service]),
        ..hooks
    };
    let core = PartCore::start(
        PathRules::new(rules()),
        migrations(),
        hooks,
        |env, hooks| {
            let env = env.clone();
            Box::pin(async move { assemble(&env, Deps::for_test(), hooks).await })
        },
    );
    core.set_password(PASSWORD);
    let cookie = sign_in(&core);
    (core, cookie)
}

fn signed_in(hooks: Hooks) -> (Core, String, FakeService) {
    let fake = FakeService::start();
    let (core, cookie) = start(fake.service_with_api("jira"), hooks);
    fake.sign_in(&core, &cookie);
    (core, cookie, fake)
}

fn account(core: &Core) -> String {
    core.state().services.first_account("jira").unwrap()
}

fn call(core: &Core) -> Result<McpResult, ServiceError> {
    let services = &core.state().services;
    core.rt
        .block_on(services.call(&account(core), "x", json!({})))
}

fn state(core: &Core) -> ServiceState {
    core.state().services.status().remove(0).state
}

fn sign_out(core: &Client, cookie: &str) {
    let account = first_account(core, cookie, "jira");
    let path = format!("/api/services/accounts/{account}/sign-in");
    let r = browser(core, cookie, "DELETE", &path, None);
    assert_eq!(r.status, 204, "{}", r.body);
}

fn send(core: &Core, body: Option<Value>) -> Result<Value, ServiceError> {
    let services = &core.state().services;
    core.rt.block_on(services.send(&account(core), PULLS, body))
}

fn number(core: &Core) -> Option<u64> {
    let sign_ins = core.state().services.sign_ins("jira");
    assert!(
        sign_ins
            .iter()
            .all(|sign_in| sign_in.id == account(core) && sign_in.name.is_none())
    );
    sign_ins.first().map(|sign_in| sign_in.number)
}

fn refusal(status: u16) -> Result<Value, ServiceError> {
    let said = format!("error {status}");
    let status = Some(status);
    Err(ServiceError::Refused { status, said })
}

#[test]
fn asks_the_api() {
    let (core, _, fake) = signed_in(Hooks::default());
    call(&core).unwrap();
    let token = fake.calls()[0].token.clone();
    let answer = json!({ "size": 1 });
    let body = json!({ "close": true });
    for (method, body) in [("GET", None), ("POST", Some(body))] {
        fake.answer_next(Step::Api, Reply::Result(answer.clone()));
        assert_eq!(send(&core, body.clone()), Ok(answer.clone()));
        let seen = fake.seen(Step::Api).pop().unwrap();
        assert_eq!(seen.method, method);
        assert_eq!(seen.path, format!("/api{PULLS}"));
        assert_eq!(seen.body, body.unwrap_or_default());
        let bearer = format!("Bearer {token}");
        assert_eq!(seen.header("authorization"), Some(bearer.as_str()));
    }
    for status in [200, 204] {
        fake.answer_next(Step::Api, Reply::Status(status));
        assert_eq!(send(&core, None), Ok(Value::Null), "{status}");
    }
}

#[test]
fn a_refused_token() {
    let (mut core, _, fake) = signed_in(Hooks::default());
    let counts = |fake: &FakeService| (fake.seen(Step::Renew).len(), fake.seen(Step::Api).len());
    fake.expire();
    assert_eq!(send(&core, None), Ok(json!({})));
    assert_eq!(counts(&fake), (1, 2));

    for _ in 0..2 {
        fake.answer_next(Step::Api, Reply::Status(401));
    }
    assert_eq!(send(&core, None), refusal(401));
    assert_eq!(counts(&fake), (2, 4));
    assert_eq!(state(&core), ServiceState::Connected);
    call(&core).unwrap();

    core.clock.advance(3600);
    assert_eq!(send(&core, None), Ok(json!({})));
    assert_eq!(counts(&fake), (3, 5));

    let forget = "UPDATE service_sign_ins SET refresh_token = NULL";
    core.db().execute(forget, []).unwrap();
    core.restart();
    fake.answer_next(Step::Api, Reply::Status(401));
    assert_eq!(send(&core, None), refusal(401));
    assert_eq!(counts(&fake), (3, 6));
    assert_eq!(state(&core), ServiceState::Connected);
    call(&core).unwrap();
}

#[test]
fn what_goes_wrong() {
    let fake = FakeService::start();
    let (core, cookie) = start(fake.service(), Hooks::default());
    fake.sign_in(&core, &cookie);
    let without_api = send(&core, None).unwrap_err();
    assert!(
        matches!(without_api, ServiceError::Refused { status: None, .. }),
        "{without_api:?}"
    );
    assert!(fake.seen(Step::Api).is_empty());

    let fake = FakeService::start();
    let (core, _) = start(fake.service_with_api("jira"), Hooks::default());
    assert_eq!(send(&core, None), Err(ServiceError::NotConnected));
    let (core, _, ended) = signed_in(Hooks::default());
    end_sign_in(&core, &ended);
    assert_eq!(send(&core, None), Err(ServiceError::SignInAgain));
    for fake in [fake, ended] {
        assert!(fake.seen(Step::Api).is_empty());
    }

    let (core, _, fake) = signed_in(Hooks {
        call_limit: Some(Duration::from_secs(1)),
        ..Hooks::default()
    });
    let post = || Some(json!({}));
    for status in [403, 404, 429] {
        for body in [None, post()] {
            fake.answer_next(Step::Api, Reply::Status(status));
            assert_eq!(send(&core, body), refusal(status));
        }
    }
    for (reply, reason) in [
        (Reply::Status(500), Reason::Status(500)),
        (Reply::Drop, Reason::Failed),
        (Reply::Garbled, Reason::Garbled),
        (Reply::Redirect(302), Reason::Redirect),
    ] {
        fake.answer_next(Step::Api, reply.clone());
        assert_eq!(send(&core, None), Err(unreachable(reason)), "{reply:?}");
        fake.answer_next(Step::Api, reply.clone());
        assert_eq!(send(&core, post()), Err(ServiceError::Unknown), "{reply:?}");
    }
    for body in [None, post()] {
        fake.answer_next(Step::Api, Reply::Redirect(307));
        assert_eq!(send(&core, body), Err(unreachable(Reason::Redirect)));
    }
    let before = fake.seen(Step::Api).len();
    let held = [fake.hold(Step::Api), fake.hold(Step::Api)];
    assert_eq!(send(&core, None), Err(unreachable(Reason::Timeout)));
    assert_eq!(send(&core, post()), Err(ServiceError::Unknown));
    drop(held);
    assert_eq!(fake.seen(Step::Api).len(), before + 2);
    assert_eq!(fake.elsewhere(), 0);
    let log = std::fs::read_to_string(core.data_dir().join("logs/core.log")).unwrap();
    assert!(log.contains("api") && !log.contains("web-app"));
}

#[test]
fn the_number_of_a_sign_in() {
    let fake = FakeService::start();
    let (mut core, cookie) = start(fake.service_with_api("jira"), Hooks::default());
    assert_eq!(number(&core), None);
    fake.sign_in(&core, &cookie);
    let first = number(&core);
    assert!(first.is_some());

    fake.expire();
    send(&core, None).unwrap();
    assert_eq!(fake.seen(Step::Renew).len(), 1);
    assert_eq!(number(&core), first);
    let body = json!({ "set": { "getJiraIssue": "off" } }).to_string();
    let path = format!("/api/services/accounts/{}/tools", account(&core));
    let r = browser(&core, &cookie, "PUT", &path, Some(&body));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(number(&core), first);

    sign_out(&core, &cookie);
    assert_eq!(number(&core), None);
    fake.sign_in(&core, &cookie);
    let second = number(&core);
    assert!(second.is_some() && second != first);

    core.restart();
    assert_eq!(number(&core), Some(0));
    end_sign_in(&core, &fake);
    assert_eq!(number(&core), None);
}

fn done() -> McpResult {
    McpResult {
        content: vec![json!({ "type": "text", "text": "done" })],
        is_error: false,
    }
}

fn no_answer<T>(reason: Reason) -> Result<T, ServiceError> {
    Err(unreachable(reason))
}

fn refused_with<T>(status: Option<u16>, said: &str) -> Result<T, ServiceError> {
    let said = said.to_string();
    Err(ServiceError::Refused { status, said })
}

#[test]
fn the_whole_list() {
    let one = OneService::signed_in();
    let tools: Vec<Value> = ["e", "b", "d", "a", "c"].map(tool).to_vec();
    one.fake.set_tools(tools.clone());
    for sse in [false, true] {
        one.fake.sse(sse);
        for (size, pages) in [(100, 1), (2, 3)] {
            one.fake.page_size(size);
            let before = one.fake.seen(Step::List).len();
            let read = one.read_tools().unwrap();
            assert_eq!(read, tools, "sse {sse}, pages of {size}");
            assert_eq!(one.fake.seen(Step::List).len() - before, pages);
        }
    }
}

#[test]
fn one_connection_for_many_calls() {
    let one = OneService::signed_in();
    let args = json!({ "issue": "A-1" });
    let answer = one.call_with("getJiraIssue", args.clone());
    assert_eq!(answer.unwrap(), done());
    one.call_with("other", json!({})).unwrap();

    let initialize = one.fake.seen(Step::Initialize);
    assert_eq!(initialize.len(), 1);
    let params = &initialize[0].body["params"];
    assert_eq!(params["protocolVersion"], "2025-06-18");
    assert_eq!(params["clientInfo"]["name"], "Alweice");
    let initialized = one.fake.seen(Step::Initialized);
    assert_eq!(initialized.len(), 1);
    let calls = one.fake.seen(Step::Call);
    let session = initialized[0].header("mcp-session-id").unwrap();
    for seen in initialized.iter().chain(&calls) {
        assert_eq!(seen.header("mcp-protocol-version"), Some("2025-06-18"));
        assert_eq!(seen.header("mcp-session-id"), Some(session));
    }
    let calls = one.fake.calls();
    assert_eq!(calls.len(), 2);
    let first = (calls[0].tool.as_str(), &calls[0].args);
    assert_eq!(first, ("getJiraIssue", &args));
}

#[test]
fn an_answer_that_is_too_large() {
    let one = OneService::signed_in();
    let text = "a".repeat(9 * 1024 * 1024);
    let result = json!({ "content": [{ "type": "text", "text": text }] });
    one.fake.answer_next(Step::Call, Reply::Result(result));
    assert_eq!(one.call().unwrap(), McpResult::too_large());
}

#[test]
fn what_a_service_refuses() {
    let one = OneService::signed_in();
    let no_such_tool = Reply::RpcError("No such tool".to_string());
    let stream = Reply::EventStream {
        status: 403,
        open: false,
    };
    for (reply, status, why) in [
        (no_such_tool, None, "No such tool"),
        (Reply::Status(403), Some(403), "error 403"),
        (Reply::Status(422), Some(422), "error 422"),
        (stream, Some(403), "error 403"),
    ] {
        let before = one.fake.calls().len();
        one.fake.answer_next(Step::Call, reply);
        assert_eq!(one.call(), refused_with(status, why));
        assert_eq!(one.fake.calls().len(), before + 1);
    }
}

#[test]
fn what_was_surely_not_done() {
    let mut one = OneService::signed_in();
    one.core.restart();
    one.fake.answer_next(Step::Initialize, Reply::Status(500));
    assert_eq!(one.call(), no_answer(Reason::Status(500)));
    let other = json!({ "protocolVersion": "1999-01-01" });
    one.fake.answer_next(Step::Initialize, Reply::Result(other));
    assert_eq!(one.call(), no_answer(Reason::Version));
    assert!(one.fake.calls().is_empty());

    for (sent, expected) in [
        (false, unreachable(Reason::Failed)),
        (true, ServiceError::Unknown),
    ] {
        let reason = Reason::Failed;
        let outcome = Effect::Possible.mcp_outcome(Err(Failure { reason, sent }), Some(1));
        assert!(matches!(outcome, Outcome::Error(e) if e == expected));
    }
}

#[test]
fn an_answer_that_never_comes() {
    let one = OneService::signed_in();
    for (step, expected) in [
        (Step::Initialize, unreachable(Reason::Timeout)),
        (Step::Call, ServiceError::Unknown),
    ] {
        let calls = one.fake.calls().len();
        one.in_paused_time(Hooks::default(), async |services| {
            let held = one.fake.hold(step);
            let limit = services.0.limits.call;
            let account = services.first_account("jira").unwrap();
            let call = async move { services.call(&account, "x", json!({})).await };
            let call = tokio::spawn(call);
            let _held = reached(held).await;
            tokio::time::advance(limit).await;
            assert!(is_over(&call).await, "{step:?}");
            assert_eq!(call.await.unwrap(), Err(expected), "{step:?}");
        });
        let more = usize::from(step == Step::Call);
        assert_eq!(one.fake.calls().len(), calls + more, "{step:?}");
    }
}

#[test]
fn what_may_have_been_done() {
    let one = OneService::signed_in();
    let stream = Reply::EventStream {
        status: 503,
        open: false,
    };
    for (at, reply) in [
        Reply::Status(502),
        Reply::Redirect(302),
        Reply::Drop,
        Reply::Garbled,
        Reply::Result(json!({ "neither": 1 })),
        stream,
    ]
    .into_iter()
    .enumerate()
    {
        one.fake.answer_next(Step::Call, reply.clone());
        assert_eq!(one.call(), Err(ServiceError::Unknown), "{reply:?}");
        assert_eq!(one.fake.calls().len(), at + 1, "{reply:?}");
    }
    assert_eq!(one.fake.elsewhere(), 0);
}

#[test]
fn a_list_in_a_stream_that_is_refused() {
    let one = OneService::signed_in();
    for open in [false, true] {
        let stream = Reply::EventStream { status: 503, open };
        one.fake.answer_next(Step::List, stream);
        assert_eq!(one.read_tools(), no_answer(Reason::Status(503)));
    }
}

#[test]
fn an_expired_connection_starts_again() {
    let one = OneService::signed_in();
    one.call().unwrap();
    let stream = Reply::EventStream {
        status: 404,
        open: false,
    };
    for (again, reply) in [Reply::Status(404), stream].into_iter().enumerate() {
        one.fake.answer_next(Step::Call, reply);
        assert_eq!(one.call().unwrap(), done());
        assert_eq!(one.fake.seen(Step::Initialize).len(), again + 2);
        assert_eq!(one.fake.calls().len(), 2 * again + 3);
    }

    one.fake.answer_next(Step::Call, Reply::Status(404));
    one.fake.answer_next(Step::Call, Reply::Status(404));
    assert_eq!(one.call(), refused_with(Some(404), "error 404"));
    assert_eq!(one.fake.calls().len(), 7);
}

#[test]
fn not_connected() {
    let one = OneService::jira();
    assert_eq!(one.call(), Err(ServiceError::NotConnected));
    assert_eq!(one.read_tools(), Err(ServiceError::NotConnected));
    for step in [Step::Initialize, Step::Probe] {
        assert!(one.fake.seen(step).is_empty(), "{step:?}");
    }
}

#[test]
fn one_limit_for_everything() {
    let one = OneService::jira();
    one.fake.tokens_last(60);
    one.sign_in_and_list();
    let calls = one.fake.calls().len();
    one.in_paused_time(Hooks::default(), async |services| {
        let limit = services.0.limits.call;
        let steps = [Step::Renew, Step::Initialize, Step::Call];
        let [renew, initialize, never] = steps.map(|step| one.fake.hold(step));
        let account = services.first_account("jira").unwrap();
        let call = async move { services.call(&account, "x", json!({})).await };
        let call = tokio::spawn(call);
        for held in [renew, initialize] {
            let held = reached(held).await;
            tokio::time::advance(limit / 4).await;
            held.release();
        }
        let _never = reached(never).await;
        let second = Duration::from_secs(1);
        tokio::time::advance(limit / 2 - second).await;
        assert!(!is_over(&call).await);
        tokio::time::advance(second).await;
        assert!(is_over(&call).await);
        assert_eq!(call.await.unwrap(), Err(ServiceError::Unknown));
    });
    assert_eq!(one.fake.calls().len(), calls + 1);
}
