use hub_agent_base::session::{HubCommand, HubEvent, HubNews, Mail};
use serde_json::{Value, json};

use crate::sessions::live::tests::{ev, live, request, subscribe, turn_done};
use crate::sessions::tests::team::{
    COMPUTER, Rig, answers_at_once, member, nearly_full, new_script, peer, plain_mail, report_mail,
    report_mail_from, turn_failed, until_event, wait_until,
};
use crate::sessions::{Caller, LeadAnswer, SessionError, Subscription, TeamMail};

fn status(id: &str, state: &str) -> Value {
    json!({"id": id, "state": state})
}

fn over(id: &str, end: &str) -> Value {
    json!({"id": id, "state": "over", "end": end})
}

fn kept(id: &str, why: &str) -> Value {
    json!({"id": id, "state": "kept", "why": why})
}

async fn told_until(sub: &mut Subscription, last: &Value) -> Vec<Value> {
    let is_last = |e: &Value| e["type"] == "session.team_mail" && e["data"] == *last;
    let events = until_event(sub, is_last).await;
    let mails = events
        .into_iter()
        .filter(|e| e["type"] == "session.team_mail");
    mails.map(|mut e| e["data"].take()).collect()
}

fn asking_script(after_answer: Value, rest: Value) -> Value {
    let mut live = json!({
        "prompts": [{"match": "ask", "steps": [request("q1")]}, {"steps": [turn_done()]}],
        "answers": [{"steps": after_answer}],
    });
    for (key, value) in rest.as_object().unwrap() {
        live[key] = value.clone();
    }
    new_script(live)
}

fn never_read() -> Value {
    json!({"addPrompts": [{"read": "never"}]})
}

fn dropped(prompt: &str) -> Value {
    ev(
        "prompt_dropped",
        json!({"promptId": prompt, "reason": "no room"}),
    )
}

fn asks(state: &str) -> Value {
    let request = json!({"requestId": "g1-q1", "kind": "permission", "title": "git push",
                         "body": null, "options": []});
    let report = json!({"state": state, "request": request});
    report_mail_from("01WORKER", report, "")
}

const NOTHING: [&str; 0] = [];

impl Rig {
    async fn waiting_for_an_answer(&self) -> String {
        let id = self.quiet().await;
        self.tell(&id, "ask").await;
        assert_eq!(self.wait_request(&id).await, "g1-q1");
        id
    }

    async fn allow(&self, id: &str) {
        self.answer(id, "g1-q1", "allow").await.unwrap();
    }

    fn given(&self, text: &str) -> usize {
        let has_text = |call: &Value| call["text"].as_str().is_some_and(|t| t.contains(text));
        self.calls().iter().filter(|call| has_text(call)).count()
    }

    async fn keep(&self, to: &str, id: &str, mail: &Value) -> Value {
        let status = self.post_mail(to, id, mail, false, false).await.unwrap();
        let status = json!(status);
        assert_eq!(status["state"], "kept");
        status
    }

    async fn unread(&self, id: &str) -> Value {
        self.listed(id).await["unread"].take()
    }

    async fn users_items(&self, id: &str) -> Vec<Value> {
        let mut items = self.items(id).await["items"].take();
        let items = std::mem::take(items.as_array_mut().unwrap());
        items.into_iter().filter(|i| i["type"] == "user").collect()
    }

    async fn twice_dropped(&self, mail: &str) -> String {
        let steps = json!([dropped("p2"), turn_done(), dropped("p4")]);
        self.write_script(asking_script(steps, never_read()));
        let mut sub = subscribe(&self.sessions).await;
        let id = self.waiting_for_an_answer().await;
        self.send_mail(&id, mail, &plain_mail("01W1", "second letter"))
            .await;
        self.tell(&id, "still unread").await;
        self.allow(&id).await;
        told_until(&mut sub, &status(mail, "dropped")).await;
        id
    }

    async fn is_told_to_go_on(&self, id: &str) -> bool {
        let of_agent = self.listed(id).await["agentSessionId"].clone();
        self.sessions.go_on().await;
        self.items(id).await;
        let go_on = news(HubEvent::NotUpdated);
        self.calls()
            .iter()
            .any(|call| call["agentSessionId"] == of_agent && call["text"] == go_on)
    }

    async fn asked_then_stopped_by_the_lead(&self, interrupt: Value) -> String {
        let rest = json!({"interrupt": interrupt, "addPrompts": [{"read": "never"}]});
        self.write_script(asking_script(json!([]), rest));
        let id = self.waiting_for_an_answer().await;
        let lead = member("01LEADA", "Ship v1");
        self.put_lead(&id, &lead).await.unwrap();
        let before = format!("before {id}");
        self.send_mail(&id, &before, &plain_mail("01W1", "Before"))
            .await;
        self.sessions.ask_to_stop().await;
        self.sessions.stop_for_lead(&id).await.unwrap();
        id
    }
}

fn news(event: HubEvent) -> String {
    let news = HubNews {
        event,
        schedules: false,
        unanswered: false,
        idle: false,
    };
    Mail::from_hub(COMPUTER, news).to_prompt()
}

#[tokio::test(start_paused = true)]
async fn a_mail_is_followed() {
    let rig = Rig::new();
    let runs_on = json!({"match": "runs on", "steps": []});
    let fails = json!({"match": "fails", "steps": [turn_failed("no network")]});
    let mut script = asking_script(json!([turn_done()]), json!({}));
    let prompts = script["live"]["prompts"].as_array_mut().unwrap();
    prompts.splice(0..0, [runs_on, fails]);
    rig.write_script(script);
    let mut sub = subscribe(&rig.sessions).await;

    let idle = rig.quiet().await;
    let runs_on = plain_mail("01W1", "runs on");
    let answered = rig.send_mail(&idle, "m1", &runs_on).await;
    assert_eq!(answered, status("m1", "read"));
    rig.stop(&idle).await;
    let end = over("m1", "stopped");
    assert_eq!(told_until(&mut sub, &end).await, [answered, end.clone()]);
    let again = rig
        .send_mail(&idle, "m1", &plain_mail("01W1", "again"))
        .await;
    assert_eq!(again, end);

    rig.send_mail(&idle, "m2", &plain_mail("01W1", "fails"))
        .await;
    let end = over("m2", "failed");
    assert_eq!(
        told_until(&mut sub, &end).await,
        [status("m2", "read"), end]
    );

    let busy = rig.waiting_for_an_answer().await;
    let answered = rig
        .send_mail(&busy, "m3", &report_mail("done", "All good"))
        .await;
    assert_eq!(answered, status("m3", "waiting"));
    assert_eq!(rig.stored_mail(&busy), ["m3"]);
    rig.allow(&busy).await;
    let end = over("m3", "done");
    let told = told_until(&mut sub, &end).await;
    assert_eq!(told, [answered, status("m3", "read"), end]);
    assert_eq!(rig.stored_mail(&busy), NOTHING);
}

#[tokio::test(start_paused = true)]
async fn a_dropped_mail_is_given_once_more() {
    let rig = Rig::new();
    rig.write_script(asking_script(
        json!([dropped("p2"), turn_done()]),
        never_read(),
    ));
    let mut sub = subscribe(&rig.sessions).await;
    let id = rig.waiting_for_an_answer().await;
    rig.send_mail(&id, "once", &plain_mail("01W1", "first letter"))
        .await;
    rig.allow(&id).await;
    let end = over("once", "done");
    let told = told_until(&mut sub, &end).await;
    assert_eq!(
        told,
        [status("once", "waiting"), status("once", "read"), end]
    );
    assert_eq!(rig.given("first letter"), 2);
    assert_eq!(rig.stored_mail(&id), NOTHING);
}

#[tokio::test(start_paused = true)]
async fn a_mail_dropped_twice_is_not_given_a_third_time() {
    let rig = Rig::new();
    let id = rig.twice_dropped("twice").await;
    rig.tell(&id, "one more").await;
    assert_eq!(rig.calls_named("add_prompt").len(), 4);
    assert_eq!(rig.stored_mail(&id), ["twice"]);
}

#[tokio::test(start_paused = true)]
async fn a_stop_keeps_it_for_later() {
    let rig = Rig::new();
    for unread in ["drop", "defer"] {
        let stops = json!({"interrupt": {"unread": unread}, "addPrompts": [{"read": "never"}]});
        rig.write_script(asking_script(json!([]), stops));
        let mut sub = subscribe(&rig.sessions).await;
        let id = rig.waiting_for_an_answer().await;
        let text = format!("to {unread}");
        rig.send_mail(&id, unread, &plain_mail("01W1", &text)).await;
        rig.stop(&id).await;
        let last = kept(unread, "stopped");
        let told = told_until(&mut sub, &last).await;
        assert_eq!(told.last(), Some(&last));
        rig.wait_idle(&id).await;
        assert_eq!(rig.stored_mail(&id), [unread]);
        assert_eq!(rig.given(&text), 1);
        let again = rig
            .send_mail(&id, unread, &plain_mail("01W1", "again"))
            .await;
        assert_eq!(again, last);
        assert_eq!(rig.given("again"), 0);

        let turns = rig.calls_named("prompt").len();
        rig.tell(&id, &format!("next after {unread}")).await;
        let end = over(unread, "done");
        let told = told_until(&mut sub, &end).await;
        assert_eq!(told, [status(unread, "read"), end]);
        assert_eq!(rig.calls_named("prompt").len(), turns + 1);
        let times = if unread == "drop" { 2 } else { 1 };
        assert_eq!(rig.given(&text), times);
        assert_eq!(rig.stored_mail(&id), NOTHING);
    }
}

#[tokio::test(start_paused = true)]
async fn kept_without_waking() {
    let rig = Rig::new();
    let fill = json!({"match": "fill", "steps": [nearly_full()]});
    rig.write_script(new_script(
        json!({"prompts": [fill, {"steps": [turn_done()]}]}),
    ));
    let (idle, ended) = (rig.quiet().await, rig.quiet().await);
    let filling = rig.quiet().await;
    rig.end(&ended).await;
    let mail = plain_mail("01W1", "For later");
    let later = rig.keep(&idle, "m1", &mail).await;
    assert_eq!(later, kept("m1", "later"));
    assert_eq!(
        rig.send_mail(&ended, "m2", &mail).await,
        kept("m2", "ended")
    );
    rig.tell(&filling, "fill").await;
    rig.wait_ended(&filling).await;
    assert_eq!(rig.send_mail(&idle, "m3", &mail).await, kept("m3", "quota"));
    assert_eq!(
        rig.send_mail(&ended, "m4", &mail).await,
        kept("m4", "quota")
    );
    assert_eq!(rig.stored_mail(&idle), ["m1", "m3"]);
    assert_eq!(rig.stored_mail(&ended), ["m2", "m4"]);
    assert_eq!(rig.calls_named("start").len(), 3);
    assert_eq!(rig.given("For later"), 0);
}

#[tokio::test(start_paused = true)]
async fn one_that_ended_is_started_when_asked() {
    let rig = Rig::new();
    let id = rig.quiet().await;
    rig.write_resumable(&id, answers_at_once()).await;
    rig.end(&id).await;
    let mail = plain_mail("01W1", "Wake up");
    let from_another_hub = TeamMail {
        id: "m1".to_string(),
        mail: serde_json::from_value(mail.clone()).unwrap(),
        wake: true,
        start: true,
    };
    let caller = Caller::Elsewhere {
        launch: None,
        tools: None,
    };
    let (sent, launch) = rig.sessions.team_mail(&id, from_another_hub, caller).await;
    assert_eq!(sent.unwrap().id, "m1");
    let now = rig.listed(&id).await;
    assert_eq!(now["owner"], launch.unwrap().label());
    assert_eq!(rig.given("Wake up"), 1);
    assert_eq!(now["state"], "running");

    rig.end(&id).await;
    let broken = json!({"agentSessionId": null, "error": {"kind": "spawn", "message": "x"}});
    rig.write_script(live(broken, json!({})));
    let refused = rig.post_mail(&id, "m2", &mail, true, true).await;
    let why = "Couldn't start the CLI: x".to_string();
    assert_eq!(refused, Err(SessionError::AgentStartFailed(why)));
    assert_eq!(rig.stored_mail(&id), NOTHING);
}

#[tokio::test(start_paused = true)]
async fn a_mail_the_agent_refuses_is_not_kept() {
    let rig = Rig::new();
    let id = rig.quiet().await;
    let refuses = json!({"prompts": [{"error": {"kind": "rejected", "message": "busy"}}]});
    rig.write_script(new_script(refuses));
    let mail = plain_mail("01W1", "Hello");
    let refused = rig.post_mail(&id, "m1", &mail, true, false).await;
    assert_eq!(refused, Err(SessionError::AgentRejected("busy".into())));
    assert_eq!(rig.stored_mail(&id), NOTHING);
}

#[tokio::test(start_paused = true)]
async fn the_same_id_again() {
    let rig = Rig::new();
    let id = rig.quiet().await;
    let mail = plain_mail("01W1", "Only once");
    rig.send_mail(&id, "read", &mail).await;
    wait_until("the end of the turn", async || {
        rig.send_mail(&id, "read", &mail).await == over("read", "done")
    })
    .await;
    assert_eq!(rig.given("Only once"), 1);
    let kept_one = rig.keep(&id, "kept", &mail).await;
    assert_eq!(rig.send_mail(&id, "kept", &mail).await, kept_one);
    assert_eq!(rig.given("Only once"), 1);

    let id = rig.twice_dropped("dropped").await;
    let before = rig.given("second letter");
    let again = rig
        .send_mail(&id, "dropped", &plain_mail("01W1", "second letter"))
        .await;
    assert_eq!(again, status("dropped", "waiting"));
    assert_eq!(rig.given("second letter"), before + 1);
}

#[tokio::test(start_paused = true)]
async fn requests_are_not_kept() {
    let rig = Rig::new();
    let id = rig.quiet().await;
    for state in ["asks", "reminder"] {
        let not_now = rig.keep(&id, state, &asks(state)).await;
        assert_eq!(not_now, kept(state, "later"));
        assert_eq!(rig.stored_mail(&id), NOTHING);
        let mut sub = subscribe(&rig.sessions).await;
        rig.send_mail(&id, state, &asks(state)).await;
        told_until(&mut sub, &over(state, "done")).await;
    }
    rig.write_script(asking_script(json!([]), never_read()));
    let mut sub = subscribe(&rig.sessions).await;
    let busy = rig.waiting_for_an_answer().await;
    let waiting = rig.send_mail(&busy, "waits", &asks("asks")).await;
    assert_eq!(waiting, status("waits", "waiting"));
    rig.end(&busy).await;
    told_until(&mut sub, &kept("waits", "ended")).await;
    wait_until("the request to be forgotten", async || {
        rig.stored_mail(&busy).is_empty()
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn what_is_unread() {
    let rig = Rig::new();
    rig.write_script(asking_script(json!([turn_done()]), json!({})));
    let id = rig.waiting_for_an_answer().await;
    assert_eq!(rig.unread(&id).await, json!({}));
    let mut sub = subscribe(&rig.sessions).await;
    for (mail, from) in [("m1", "01W1"), ("m2", "01W2"), ("m3", "01W1")] {
        rig.send_mail(&id, mail, &plain_mail(from, "Hello")).await;
    }
    rig.send_mail(&id, "m4", &report_mail("done", "All good"))
        .await;
    let all = json!({"01W1": 2, "01W2": 1});
    assert_eq!(rig.unread(&id).await, all);
    until_event(&mut sub, |e| {
        e["type"] == "session.patch" && e["data"]["unread"] == all
    })
    .await;
    rig.allow(&id).await;
    until_event(&mut sub, |e| {
        e["type"] == "session.patch" && e["data"]["unread"] == json!({})
    })
    .await;
    assert_eq!(rig.unread(&id).await, json!({}));
}

#[tokio::test(start_paused = true)]
async fn kept_over_a_restart() {
    let mut rig = Rig::new();
    let id = rig.quiet().await;
    rig.write_resumable(&id, answers_at_once()).await;
    let answered = json!({"state": "answered", "requestId": "g1-q1", "label": "Allow once",
                          "by": "user"});
    let left = json!({"state": "left", "how": "moved"});
    let joined = json!({"state": "joined"});
    let of_another = report_mail_from("01W2", json!({"state": "done"}), "Of another");
    let mails = [
        ("m1", report_mail("done", "First result")),
        ("m2", report_mail_from("01WORKER", joined, "")),
        ("m3", report_mail_from("01WORKER", answered, "")),
        ("other", of_another),
        ("m4", report_mail("failed", "Second result")),
        ("m5", plain_mail("01WORKER", "A question")),
        ("m6", report_mail_from("01WORKER", left, "")),
    ];
    for (mail_id, mail) in &mails {
        rig.keep(&id, mail_id, mail).await;
    }
    let left_over = ["m2", "m3", "other", "m4", "m5", "m6"];
    assert_eq!(rig.stored_mail(&id), left_over);

    rig.restart().await;
    assert_eq!(rig.stored_mail(&id), left_over);
    let again = rig.send_mail(&id, "m5", &mails[5].1).await;
    assert_eq!(again, kept("m5", "ended"));
    rig.resume(&id).await;
    rig.tell(&id, "Go on").await;
    wait_until("the message", async || {
        !rig.users_items(&id).await.is_empty()
    })
    .await;
    let expected: Vec<&Value> = mails[1..].iter().map(|(_, mail)| mail).collect();
    assert_eq!(rig.users_items(&id).await[0]["notes"], json!(expected));
    assert_eq!(rig.stored_mail(&id), NOTHING);
}

fn add_picture(rig: &Rig) -> String {
    let id = format!("{}.gif", "a".repeat(64));
    let dir = rig.fx.data.join(crate::attachments::DIR);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(&id), "GIF89a").unwrap();
    id
}

enum Next {
    Text,
    WithAPicture(String),
    Letter,
}

#[tokio::test(start_paused = true)]
async fn kept_ones_go_with_the_next() {
    let rig = Rig::new();
    let id = rig.quiet().await;
    let mut sub = subscribe(&rig.sessions).await;
    let result = report_mail("done", "All good");
    let letter = plain_mail("01W2", "A question");
    let notes = json!([result, letter]);
    let nexts = [
        (Next::Text, "Just text"),
        (Next::WithAPicture(add_picture(&rig)), "With a picture"),
        (Next::Letter, "By letter"),
    ];
    for (n, (next, text)) in nexts.iter().enumerate() {
        rig.keep(&id, &format!("one {n}"), &result).await;
        rig.keep(&id, &format!("two {n}"), &letter).await;
        let before = rig.calls_named("prompt").len();
        match next {
            Next::Text => rig.tell(&id, text).await,
            Next::WithAPicture(picture) => {
                let pictures = [picture.clone()];
                let sent = rig.sessions.prompt(&id, text, &pictures).await;
                sent.unwrap();
            }
            Next::Letter => {
                rig.send_mail(&id, "next", &plain_mail("01W3", text)).await;
            }
        }
        let events = until_event(&mut sub, |e| e["type"] == "session.user_message").await;
        let queued = events.iter().find(|e| e["type"] == "session.prompt_queued");
        for shown in [&queued.unwrap()["data"], &events.last().unwrap()["data"]] {
            assert_eq!((&shown["text"], &shown["notes"]), (&json!(text), &notes));
        }
        rig.wait_idle(&id).await;
        let item = rig.users_items(&id).await.pop().unwrap();
        assert_eq!((&item["text"], &item["notes"]), (&json!(text), &notes));
        let given = rig.calls_named("prompt").split_off(before);
        assert_eq!(given.len(), 1);
        let given = given[0]["text"].as_str().unwrap();
        assert!(
            given.contains("All good") && given.contains("A question"),
            "{given}"
        );
        assert_eq!(rig.stored_mail(&id), NOTHING);
    }
}

#[tokio::test(start_paused = true)]
async fn a_skill_takes_no_kept_mail_with_it() {
    let rig = Rig::new();
    let id = rig.quiet().await;
    let mut sub = subscribe(&rig.sessions).await;
    let letter = plain_mail("01W2", "A question");
    rig.keep(&id, "waits", &letter).await;
    rig.tell(&id, "/my-skill args").await;
    let events = until_event(&mut sub, |e| e["type"] == "session.user_message").await;
    assert_eq!(events.last().unwrap()["data"].get("notes"), None);
    assert!(
        events
            .iter()
            .all(|e| e["data"]["id"] != "waits" || e["data"]["state"] == "kept")
    );
    assert_eq!(rig.stored_mail(&id), ["waits"]);
    let again = rig.send_mail(&id, "waits", &letter).await;
    assert_eq!(again, kept("waits", "later"));
    rig.tell(&id, "Go on").await;
    told_until(&mut sub, &over("waits", "done")).await;
    let given = rig.calls_named("prompt");
    assert_eq!(given.len(), 2);
    assert_eq!(given[0]["text"], "/my-skill args");
    let with_letter = given[1]["text"].as_str().unwrap();
    assert!(with_letter.contains("A question"), "{with_letter}");
    assert_eq!(rig.stored_mail(&id), NOTHING);

    rig.keep(&id, "goes", &letter).await;
    rig.send_mail(&id, "slash", &plain_mail("01W3", "/not-a-skill"))
        .await;
    told_until(&mut sub, &over("goes", "done")).await;

    rig.tell(&id, "Nothing kept").await;
    let events = until_event(&mut sub, |e| e["data"]["text"] == "Nothing kept").await;
    assert_eq!(events.last().unwrap()["data"].get("notes"), None);
}

#[tokio::test(start_paused = true)]
async fn a_dropped_message_leaves_what_it_carried() {
    let rig = Rig::new();
    rig.write_script(asking_script(json!([]), never_read()));
    let id = rig.waiting_for_an_answer().await;
    let mail = plain_mail("01W1", "Do not lose me");
    rig.keep(&id, "m1", &mail).await;
    let mut sub = subscribe(&rig.sessions).await;
    rig.tell(&id, "Dropped by the Stop").await;
    rig.stop(&id).await;
    let last = kept("m1", "stopped");
    let told = told_until(&mut sub, &last).await;
    assert_eq!(told[told.len() - 2..], [status("m1", "waiting"), last]);
    assert_eq!(rig.stored_mail(&id), ["m1"]);

    rig.wait_idle(&id).await;
    let compact = HubCommand::Compact { instruction: None };
    rig.sessions.command(&id, compact).await.unwrap();
    until_event(&mut sub, |e| e["type"] == "session.compact_ended").await;
    assert_eq!(rig.stored_mail(&id), ["m1"]);
    assert_eq!(rig.given("Do not lose me"), 1);

    rig.wait_idle(&id).await;
    let refuses = json!({"prompts": [{"error": {"kind": "rejected", "message": "busy"}}]});
    rig.write_script(new_script(refuses));
    let refused = rig.sessions.prompt(&id, "Refused", &[]).await;
    assert_eq!(refused, Err(SessionError::AgentRejected("busy".into())));
    assert_eq!(rig.stored_mail(&id), ["m1"]);

    rig.write_script(answers_at_once());
    rig.tell(&id, "At last").await;
    told_until(&mut sub, &over("m1", "done")).await;
    assert_eq!(rig.given("Do not lose me"), 3);
    assert_eq!(rig.stored_mail(&id), NOTHING);
}

#[tokio::test(start_paused = true)]
async fn a_request_cut_off_by_a_restart_is_gone() {
    let mut rig = Rig::new();
    rig.write_script(asking_script(json!([]), never_read()));
    let id = rig.waiting_for_an_answer().await;
    for (mail_id, mail) in [
        ("asks", asks("asks")),
        ("letter", plain_mail("01W1", "A question")),
        ("reminder", asks("reminder")),
    ] {
        let sent = rig.send_mail(&id, mail_id, &mail).await;
        assert_eq!(sent, status(mail_id, "waiting"));
    }
    assert_eq!(rig.stored_mail(&id), ["asks", "letter", "reminder"]);
    rig.restart().await;
    assert_eq!(rig.stored_mail(&id), ["letter"]);
}

#[tokio::test(start_paused = true)]
async fn a_report_without_text_gives_no_title() {
    let rig = Rig::new();
    let id = rig.quiet().await;
    let mut sub = subscribe(&rig.sessions).await;
    rig.send_mail(&id, "m1", &asks("asks")).await;
    told_until(&mut sub, &over("m1", "done")).await;
    assert_eq!(rig.listed(&id).await["title"], "");
    rig.tell(&id, "Ship version two").await;
    wait_until("the title", async || {
        rig.listed(&id).await["title"] == "Ship version two"
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_failed_turn_leaves_mail_for_later_not_for_the_end() {
    let rig = Rig::new();
    let deferred = ev("prompt_deferred", json!({"promptId": "p2"}));
    let steps = json!([deferred, turn_failed("no network")]);
    rig.write_script(asking_script(steps, never_read()));
    let mut sub = subscribe(&rig.sessions).await;
    let id = rig.waiting_for_an_answer().await;
    let mail = plain_mail("01W1", "A question");
    rig.send_mail(&id, "m1", &mail).await;
    rig.allow(&id).await;
    let told = told_until(&mut sub, &kept("m1", "later")).await;
    assert_eq!(told, [status("m1", "waiting"), kept("m1", "later")]);
    rig.wait_idle(&id).await;
    assert_eq!(rig.listed(&id).await["state"], "running");
    rig.end(&id).await;
    let again = rig.send_mail(&id, "m1", &mail).await;
    assert_eq!(again, kept("m1", "ended"));
}

#[tokio::test(start_paused = true)]
async fn the_hubs_own_message_carries_no_mail() {
    let rig = Rig::new();
    rig.write_script(asking_script(json!([]), never_read()));
    let id = rig.waiting_for_an_answer().await;
    let letter = plain_mail("01W1", "New work");
    rig.keep(&id, "m1", &letter).await;
    rig.sessions.ask_to_stop().await;
    wait_until("the message of the Hub", async || {
        rig.calls_named("add_prompt").len() == 1
    })
    .await;
    let told = rig.calls_named("add_prompt");
    assert_eq!(told[0]["text"], news(HubEvent::Stop));
    assert_eq!(rig.stored_mail(&id), ["m1"]);
    let again = rig.send_mail(&id, "m1", &letter).await;
    assert_eq!(again, kept("m1", "later"));

    rig.tell(&id, "Go on").await;
    let told = rig.calls_named("add_prompt");
    assert_eq!(told.len(), 2);
    let next = told[1]["text"].as_str().unwrap();
    assert!(next.contains("New work"), "{next}");
}

#[tokio::test(start_paused = true)]
async fn who_writes_after_the_leads_stop_decides_whether_it_goes_on() {
    let rig = Rig::new();
    let id = rig.asked_then_stopped_by_the_lead(json!({})).await;
    assert!(!rig.is_told_to_go_on(&id).await);

    let id = rig.asked_then_stopped_by_the_lead(json!({})).await;
    rig.send_mail(&id, "after", &plain_mail("01W1", "Go on"))
        .await;
    assert!(rig.is_told_to_go_on(&id).await);

    let asks_again = json!({"endTurn": false, "steps": [request("q2")]});
    let from: Mail = serde_json::from_value(json!({
        "kind": "lead", "from": peer("01LEADA", "Ship v1"), "text": "Use a copy",
    }))
    .unwrap();
    for (reason, goes_on) in [(Some(from), true), (None, false)] {
        let id = rig.asked_then_stopped_by_the_lead(asks_again.clone()).await;
        wait_until("the next request", async || {
            rig.requests(&id).await == ["g1-q2"]
        })
        .await;
        let refusal = LeadAnswer::Refuse(reason.map(Box::new));
        let refused = rig.sessions.answer_for_lead(&id, "g1-q2", refusal);
        refused.await.unwrap();
        assert_eq!(rig.is_told_to_go_on(&id).await, goes_on);
    }

    let drops = json!({"unread": "defer", "endTurn": false,
                       "steps": [dropped("p2"), turn_done()]});
    let before = rig.given("Before");
    let id = rig.asked_then_stopped_by_the_lead(drops).await;
    wait_until("the mail to be given again", async || {
        rig.given("Before") == before + 2
    })
    .await;
    assert!(!rig.is_told_to_go_on(&id).await);
}
