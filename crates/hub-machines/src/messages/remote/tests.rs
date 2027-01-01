use std::sync::atomic::{AtomicUsize, Ordering};

use axum::http::StatusCode;
use tokio::time::Instant;

use super::*;
use crate::machines::tests::{m1, row};
use crate::machines::{Reason, Route};
use crate::messages::tests::{FarSight, Hub, LAUNCH, in_sight};
use crate::messages::{InSight, MailFrom, Reach, Reached};
use crate::state::tests::comes_true;
use crate::testing::remote::{Answer as Reply, FakeRemote, Seen, serve, serve_holding};
use crate::testing::rig::{free_port, route_to};

const MAIL: &str = "/api/sessions/S1/mail";
const NOT_REACHED: &str = "Not delivered: the session's machine is offline.";
const MAY_BE_THERE: &str =
    "It is not known whether the message was delivered. Do not send it again without checking.";

fn delivered() -> ToolOutcome {
    ToolOutcome::Ok("Delivered to the session.".to_string())
}

fn err(why: &str) -> ToolOutcome {
    ToolOutcome::Err(why.to_string())
}

async fn sending_there() -> Hub {
    let there = InSight {
        reach: Reach::Ended,
        on: Some(m1()),
        machine_name: "box-m1".to_string(),
        ..in_sight("S1", 1)
    };
    Hub::seeing(vec![in_sight("MING", 2), there]).await
}

async fn reaching(
    respond: impl Fn(&Seen, usize) -> Reply + Send + Sync + 'static,
) -> (Hub, FakeRemote) {
    let (hub, remote) = (sending_there().await, serve(respond).await);
    hub.h.connect_to("m1", &remote).await;
    (hub, remote)
}

#[tokio::test]
async fn the_other_hubs_refusal_is_told_and_its_launch_kept() {
    let (hub, remote) = reaching(|_, before| {
        let elsewhere = r#"{"error":{"code":"STARTED_ELSEWHERE","message":"Another Hub's."}}"#;
        let mut answer = match before {
            0 => Reply::json(409, elsewhere),
            1 => Reply::json(500, "not ours"),
            _ => Reply::json(200, "{}"),
        };
        answer
            .headers
            .push((LAUNCH_HEADER, format!("S1:n{before}")));
        answer
    })
    .await;
    let told = hub.send("MING", "S1").await;
    assert_eq!(told, err("Not delivered: Another Hub's."));
    let answered = "Not delivered: the session's machine answered 500 Internal Server Error.";
    assert_eq!(hub.send("MING", "S1").await, err(answered));
    assert_eq!(hub.send("MING", "S1").await, delivered());

    let sent = remote.seen_at(MAIL);
    let shown: Vec<_> = sent.iter().map(|seen| seen.header(LAUNCH_HEADER)).collect();
    assert_eq!(shown, [None, Some("n0"), Some("n1")]);
    let bodies = sent.iter().map(|seen| serde_json::from_str(&seen.body));
    let bodies: Vec<Value> = bodies.map(Result::unwrap).collect();
    assert_ne!(bodies[0]["id"], bodies[1]["id"]);
    let from = json!({"session": "MING", "title": "T", "agent": "Work", "machine": "PC"});
    let whole = json!({"id": bodies[0]["id"], "from": from, "text": "hi"});
    assert_eq!(bodies[0], whole);
}

#[tokio::test]
async fn an_ended_session_on_another_machine_is_started_and_is_ours_then() {
    let (hub, remote) = reaching(|seen, _| {
        let mut answer = Reply::json(200, "{}");
        if seen.path == MAIL {
            answer.headers.push((LAUNCH_HEADER, "S1:new".to_string()));
        }
        answer
    })
    .await;
    assert_eq!(hub.send("MING", "S1").await, delivered());
    let prompts = "/api/sessions/S1/prompts";
    let asking = Asking {
        session: Some("S1".to_string()),
        launching: None,
        method: Method::POST,
        path: prompts.to_string(),
        body: Some(json!({"text": "from the page"})),
    };
    let asked = hub.state.asker().ask("m1", asking, MAIL_WAIT).await;
    assert_eq!(asked.unwrap().0, StatusCode::OK);
    let seen = remote.seen_at(prompts);
    assert_eq!(seen[0].header(LAUNCH_HEADER), Some("new"));
}

#[tokio::test]
async fn a_start_that_fails_on_another_machine_loses_the_message() {
    let failed = r#"{"error":{"code":"AGENT_START_FAILED",
        "message":"Unexpected reply from the CLI: boom"}}"#;
    let (hub, remote) = reaching(move |_, _| Reply::json(502, failed)).await;
    let told = "Not delivered: Unexpected reply from the CLI: boom";
    assert_eq!(hub.send("MING", "S1").await, err(told));
    assert_eq!(remote.seen().len(), 1);
    assert_eq!(hub.inbox.delivered(), []);
}

#[test]
fn only_what_was_surely_not_done_is_called_not_delivered() {
    let gone = |route| Err(NotSent::Gone(route));
    for (answer, told) in [
        (Err(NotSent::Unreachable("cut".to_string())), MAY_BE_THERE),
        (Err(NotSent::NotConnected("no".to_string())), NOT_REACHED),
        (gone(Route::Offline), NOT_REACHED),
        (gone(Route::Incompatible), NOT_REACHED),
        (Err(NotSent::HubMissing), NOT_REACHED),
        (Err(NotSent::TokenRenewed), NOT_REACHED),
        (Err(NotSent::Invalid), NOT_REACHED),
    ] {
        let what = format!("{answer:?}");
        assert_eq!(outcome(answer), err(told), "{what}");
    }
}

#[tokio::test]
async fn what_became_of_a_message_may_not_be_known() {
    let (hub, remote) = reaching(|_, _| Reply::cut_off()).await;
    assert_eq!(hub.send("MING", "S1").await, err(MAY_BE_THERE));
    assert_eq!(remote.seen_at(MAIL).len(), 1);

    let nowhere = route_to(free_port(), "token");
    let machines = &hub.h.machines;
    machines.connect_for_test(row("m1", 1), nowhere).await;
    assert_eq!(hub.send("MING", "S1").await, err(NOT_REACHED));

    let silent = serve_holding(|_| true, Arc::new(|_, _| Reply::json(200, "{}"))).await;
    hub.h.connect_to("m1", &silent).await;
    let mail = Mail {
        from: MailFrom {
            session: "MING".to_string(),
            title: String::new(),
            agent: String::new(),
            machine: String::new(),
        },
        text: "hi".to_string(),
    };
    let wait = Duration::from_secs(1);
    let handed = hand_over(hub.state.asker(), m1(), "S1", mail, wait).await;
    assert_eq!(handed, Ok(err(MAY_BE_THERE)));
    assert_eq!(silent.seen_at(MAIL).len(), 1);
}

#[tokio::test]
async fn a_machine_out_of_reach_takes_no_message() {
    let (hub, remote) = reaching(|_, _| Reply::json(200, "{}")).await;
    let machines = &hub.h.machines;
    machines.disconnect(&m1(), Reason::Disconnected).await;
    assert_eq!(hub.send("MING", "S1").await, err(NOT_REACHED));
    let incompatible = Route::Incompatible;
    machines.connect_for_test(row("m1", 1), incompatible).await;
    assert_eq!(hub.send("MING", "S1").await, err(NOT_REACHED));
    hub.h.connect_to("m1", &remote).await;
    assert!(remote.seen().is_empty());
}

#[tokio::test]
async fn an_answer_lost_with_the_relay_is_handed_in_later() {
    let handed_in = AtomicUsize::new(0);
    let (hub, remote) = reaching(move |seen, _| {
        let args = json!({"session": "MING", "text": "hi"});
        let request = json!({"session": "S1", "tool": "send_message", "args": args});
        match seen.method.as_str() {
            "GET" => Reply::json(200, &request.to_string()),
            _ if handed_in.fetch_add(1, Ordering::SeqCst) == 0 => Reply::cut_off(),
            _ => Reply::json(200, "{}"),
        }
    })
    .await;
    let launch = format!("S1:{LAUNCH}");
    let launches = hub.h.machines.launches();
    launches.keep(&m1(), Kind::Session, &launch).await;
    let id = Ulid::new().to_string();
    let answers = || {
        let seen = remote.seen_at(&format!("{REQUESTS_PATH}/{id}")).into_iter();
        let answers = seen.filter(|seen| seen.method == "POST");
        answers.map(|seen| seen.body).collect::<Vec<_>>()
    };
    let said = json!({"id": id, "owner": sha256_hex(LAUNCH)});
    for times in 1..=2 {
        hub.state.messages.requested("m1", &said);
        assert!(comes_true(|| answers().len() >= times).await);
    }
    let done = r#"{"ok":true,"text":"Delivered to the session."}"#;
    assert_eq!(answers(), [done, done]);
    let once = ("MING".to_string(), "hi".to_string());
    assert_eq!(hub.inbox.delivered(), [once]);
}

#[tokio::test]
async fn connecting_and_handing_over_take_70_seconds_at_most() {
    let hub = Hub::with(FarSight::new(Reached::Up, Duration::from_secs(50), None)).await;
    let launches = hub.h.machines.launches();
    let _another_mail_goes_first = launches.turn(&m1(), "FAR").await;
    tokio::time::pause();
    let asked = Instant::now();
    assert_eq!(hub.send("ME", "FAR").await, err(MAY_BE_THERE));
    assert_eq!(asked.elapsed().as_secs(), 70);
}
