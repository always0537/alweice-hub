#![cfg(feature = "testing")]

mod common;

use common::live::*;
use common::team::*;
use common::{Socket, TestCore, connect, until};
use hub_agent_base::session::{HubEvent, HubNews, Mail};
use serde_json::{Value, json};

fn status(id: &str, state: &str) -> Value {
    json!({"id": id, "state": state})
}

fn over(id: &str, end: &str) -> Value {
    json!({"id": id, "state": "over", "end": end})
}

fn kept(id: &str, why: &str) -> Value {
    json!({"id": id, "state": "kept", "why": why})
}

fn told_until(socket: &mut Socket, last: &Value) -> Vec<Value> {
    let events = until(socket, |e| {
        e["type"] == "session.team_mail" && e["data"] == *last
    });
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

fn waiting_for_an_answer(c: &TestCore, agent: &str) -> String {
    let id = quiet(c, agent);
    tell(c, &id, "ask");
    assert_eq!(wait_request(c, &id), "g1-q1");
    id
}

fn allow(c: &TestCore, id: &str) {
    answer(c, id, "g1-q1", &json!({"optionId": "allow"}));
}

fn given(c: &TestCore, text: &str) -> usize {
    let has_text = |call: &Value| call["text"].as_str().is_some_and(|t| t.contains(text));
    calls(c).iter().filter(|call| has_text(call)).count()
}

fn stop(c: &TestCore, id: &str) {
    let r = post(c, id, "interrupt", &json!({}));
    assert_eq!(r.status, 202, "{}", r.body);
}

#[test]
fn a_mail_is_followed() {
    let (c, agent) = team_core();
    let runs_on = json!({"match": "runs on", "steps": []});
    let fails = json!({"match": "fails", "steps": [turn_failed("no network")]});
    let mut script = asking_script(json!([turn_done()]), json!({}));
    let prompts = script["live"]["prompts"].as_array_mut().unwrap();
    prompts.splice(0..0, [runs_on, fails]);
    write_script(&c, script);
    let mut socket = connect(&c);

    let idle = quiet(&c, &agent);
    let answered = send_mail(&c, &idle, "m1", &plain_mail("01W1", "runs on"));
    assert_eq!(answered, status("m1", "read"));
    stop(&c, &idle);
    let end = over("m1", "stopped");
    assert_eq!(told_until(&mut socket, &end), [answered, end.clone()]);
    assert_eq!(
        send_mail(&c, &idle, "m1", &plain_mail("01W1", "again")),
        end
    );

    send_mail(&c, &idle, "m2", &plain_mail("01W1", "fails"));
    let end = over("m2", "failed");
    assert_eq!(told_until(&mut socket, &end), [status("m2", "read"), end]);

    let busy = waiting_for_an_answer(&c, &agent);
    let answered = send_mail(&c, &busy, "m3", &report_mail("done", "All good"));
    assert_eq!(answered, status("m3", "waiting"));
    assert_eq!(stored_mail(&c, &busy), ["m3"]);
    allow(&c, &busy);
    let end = over("m3", "done");
    let told = told_until(&mut socket, &end);
    assert_eq!(told, [answered, status("m3", "read"), end]);
    assert_eq!(stored_mail(&c, &busy), Vec::<String>::new());
}

fn dropped(prompt: &str) -> Value {
    ev(
        "prompt_dropped",
        json!({"promptId": prompt, "reason": "no room"}),
    )
}

#[test]
fn a_dropped_mail_is_given_once_more() {
    let (c, agent) = team_core();
    let never = json!({"addPrompts": [{"read": "never"}]});
    write_script(
        &c,
        asking_script(json!([dropped("p2"), turn_done()]), never),
    );
    let mut socket = connect(&c);
    let id = waiting_for_an_answer(&c, &agent);
    send_mail(&c, &id, "once", &plain_mail("01W1", "first letter"));
    allow(&c, &id);
    let end = over("once", "done");
    let told = told_until(&mut socket, &end);
    assert_eq!(
        told,
        [status("once", "waiting"), status("once", "read"), end]
    );
    assert_eq!(given(&c, "first letter"), 2);
    assert_eq!(stored_mail(&c, &id), Vec::<String>::new());
}

fn twice_dropped(c: &TestCore, agent: &str, mail: &str) -> String {
    let steps = json!([dropped("p2"), turn_done(), dropped("p4")]);
    let never = json!({"addPrompts": [{"read": "never"}]});
    write_script(c, asking_script(steps, never));
    let mut socket = connect(c);
    let id = waiting_for_an_answer(c, agent);
    send_mail(c, &id, mail, &plain_mail("01W1", "second letter"));
    tell(c, &id, "still unread");
    allow(c, &id);
    told_until(&mut socket, &status(mail, "dropped"));
    id
}

#[test]
fn a_mail_dropped_twice_is_not_given_a_third_time() {
    let (c, agent) = team_core();
    let id = twice_dropped(&c, &agent, "twice");
    tell(&c, &id, "one more");
    assert_eq!(calls_named(&c, "add_prompt").len(), 4);
    assert_eq!(stored_mail(&c, &id), ["twice"]);
}

#[test]
fn a_stop_keeps_it_for_later() {
    let (c, agent) = team_core();
    for unread in ["drop", "defer"] {
        let stops = json!({"interrupt": {"unread": unread}, "addPrompts": [{"read": "never"}]});
        write_script(&c, asking_script(json!([]), stops));
        let mut socket = connect(&c);
        let id = waiting_for_an_answer(&c, &agent);
        send_mail(
            &c,
            &id,
            unread,
            &plain_mail("01W1", &format!("to {unread}")),
        );
        stop(&c, &id);
        let last = kept(unread, "stopped");
        let told = told_until(&mut socket, &last);
        assert_eq!(told.last(), Some(&last));
        wait_until("the turn to end", || {
            listed(&c, &id)["turnRunning"] == false
        });
        assert_eq!(stored_mail(&c, &id), [unread]);
        assert_eq!(given(&c, &format!("to {unread}")), 1);
        assert_eq!(
            send_mail(&c, &id, unread, &plain_mail("01W1", "again")),
            last
        );
        assert_eq!(given(&c, "again"), 0);

        let turns = calls_named(&c, "prompt").len();
        tell(&c, &id, &format!("next after {unread}"));
        let end = over(unread, "done");
        let told = told_until(&mut socket, &end);
        assert_eq!(told, [status(unread, "read"), end]);
        assert_eq!(calls_named(&c, "prompt").len(), turns + 1);
        let times = if unread == "drop" { 2 } else { 1 };
        assert_eq!(given(&c, &format!("to {unread}")), times);
        assert_eq!(stored_mail(&c, &id), Vec::<String>::new());
    }
}

#[test]
fn kept_without_waking() {
    let (c, agent) = team_core();
    let fill = json!({"match": "fill", "steps": [nearly_full()]});
    write_script(
        &c,
        new_script(json!({"prompts": [fill, {"steps": [turn_done()]}]})),
    );
    let [idle, ended, filling] = [(); 3].map(|()| quiet(&c, &agent));
    end(&c, &ended);
    let mail = plain_mail("01W1", "For later");
    let later = ok(&post_mail(&c, &idle, "m1", &mail, false, false));
    assert_eq!(later, kept("m1", "later"));
    assert_eq!(send_mail(&c, &ended, "m2", &mail), kept("m2", "ended"));
    tell(&c, &filling, "fill");
    wait_ended(&c, &filling);
    assert_eq!(send_mail(&c, &idle, "m3", &mail), kept("m3", "quota"));
    assert_eq!(send_mail(&c, &ended, "m4", &mail), kept("m4", "quota"));
    assert_eq!(stored_mail(&c, &idle), ["m1", "m3"]);
    assert_eq!(stored_mail(&c, &ended), ["m2", "m4"]);
    assert_eq!(calls_named(&c, "start").len(), 3);
    assert_eq!(given(&c, "For later"), 0);
}

#[test]
fn one_that_ended_is_started_when_asked() {
    let (c, agent) = team_core();
    let id = quiet(&c, &agent);
    write_resumable(&c, &id, script());
    end(&c, &id);
    let mail = plain_mail("01W1", "Wake up");
    let r = post_mail(&c, &id, "m1", &mail, true, true);
    assert_eq!(ok(&r)["id"], "m1");
    let (of, _) = r.header(LAUNCH).unwrap().split_once(':').unwrap();
    assert_eq!(of, id);
    wait_until("the letter", || given(&c, "Wake up") == 1);
    assert_eq!(listed(&c, &id)["state"], "running");

    end(&c, &id);
    let broken = json!({"agentSessionId": null, "error": {"kind": "spawn", "message": "x"}});
    write_script(&c, live(broken, json!({})));
    let r = post_mail(&c, &id, "m2", &mail, true, true);
    assert_error(&r, 424, "AGENT_START_FAILED", "Couldn't start the CLI: x");
    assert_eq!(stored_mail(&c, &id), Vec::<String>::new());
}

#[test]
fn a_mail_the_agent_refuses_is_not_kept() {
    let (c, agent) = team_core();
    let id = quiet(&c, &agent);
    let refuses = json!({"prompts": [{"error": {"kind": "rejected", "message": "busy"}}]});
    write_script(&c, new_script(refuses));
    let r = post_mail(&c, &id, "m1", &plain_mail("01W1", "Hello"), true, false);
    assert_error(&r, 424, "AGENT_REJECTED", "busy");
    assert_eq!(stored_mail(&c, &id), Vec::<String>::new());
}

#[test]
fn the_same_id_again() {
    let (c, agent) = team_core();
    let id = quiet(&c, &agent);
    let mail = plain_mail("01W1", "Only once");
    send_mail(&c, &id, "read", &mail);
    wait_until("the end of the turn", || {
        send_mail(&c, &id, "read", &mail) == over("read", "done")
    });
    assert_eq!(given(&c, "Only once"), 1);
    let kept_one = ok(&post_mail(&c, &id, "kept", &mail, false, false));
    assert_eq!(send_mail(&c, &id, "kept", &mail), kept_one);
    assert_eq!(given(&c, "Only once"), 1);

    let id = twice_dropped(&c, &agent, "dropped");
    let before = given(&c, "second letter");
    let again = send_mail(&c, &id, "dropped", &plain_mail("01W1", "second letter"));
    assert_eq!(again, status("dropped", "waiting"));
    assert_eq!(given(&c, "second letter"), before + 1);
}

fn asks(state: &str) -> Value {
    let request = json!({"requestId": "g1-q1", "kind": "permission", "title": "git push",
                         "body": null, "options": []});
    let report = json!({"state": state, "request": request});
    report_mail_from("01WORKER", report, "")
}

#[test]
fn requests_are_not_kept() {
    let (c, agent) = team_core();
    let id = quiet(&c, &agent);
    for state in ["asks", "reminder"] {
        let not_now = ok(&post_mail(&c, &id, state, &asks(state), false, false));
        assert_eq!(not_now, kept(state, "later"));
        assert_eq!(stored_mail(&c, &id), Vec::<String>::new());
        let mut socket = connect(&c);
        send_mail(&c, &id, state, &asks(state));
        told_until(&mut socket, &over(state, "done"));
    }
    let never = json!({"addPrompts": [{"read": "never"}]});
    write_script(&c, asking_script(json!([]), never));
    let mut socket = connect(&c);
    let busy = waiting_for_an_answer(&c, &agent);
    let waiting = send_mail(&c, &busy, "waits", &asks("asks"));
    assert_eq!(waiting, status("waits", "waiting"));
    end(&c, &busy);
    told_until(&mut socket, &kept("waits", "ended"));
    assert_eq!(stored_mail(&c, &busy), Vec::<String>::new());
}

#[test]
fn what_is_unread() {
    let (c, agent) = team_core();
    write_script(&c, asking_script(json!([turn_done()]), json!({})));
    let id = waiting_for_an_answer(&c, &agent);
    let unread = || listed(&c, &id)["unread"].clone();
    assert_eq!(unread(), json!({}));
    let mut socket = connect(&c);
    for (mail, from) in [("m1", "01W1"), ("m2", "01W2"), ("m3", "01W1")] {
        send_mail(&c, &id, mail, &plain_mail(from, "Hello"));
    }
    send_mail(&c, &id, "m4", &report_mail("done", "All good"));
    let all = json!({"01W1": 2, "01W2": 1});
    assert_eq!(unread(), all);
    until(&mut socket, |e| {
        e["type"] == "session.patch" && e["data"]["unread"] == all
    });
    allow(&c, &id);
    until(&mut socket, |e| {
        e["type"] == "session.patch" && e["data"]["unread"] == json!({})
    });
    assert_eq!(unread(), json!({}));
}

fn keep(c: &TestCore, to: &str, id: &str, mail: &Value) {
    let status = ok(&post_mail(c, to, id, mail, false, false));
    assert_eq!(status["state"], "kept");
}

fn add_picture(c: &TestCore) -> Value {
    let bearer = c.bearer();
    let headers = [
        ("Authorization", bearer.as_str()),
        ("X-Alweice-Upload", "1"),
    ];
    let r = c.req("PUT", "/api/attachments", &headers, Some("GIF89a"));
    ok(&r)["id"].clone()
}

fn users_items(c: &TestCore, id: &str) -> Vec<Value> {
    let items = items(c, id)["items"].as_array().unwrap().clone();
    items.into_iter().filter(|i| i["type"] == "user").collect()
}

#[test]
fn kept_over_a_restart() {
    let (mut c, agent) = team_core();
    let id = quiet(&c, &agent);
    write_resumable(&c, &id, script());
    let answered = json!({"state": "answered", "requestId": "g1-q1", "label": "Allow once",
                          "by": "user"});
    let left = json!({"state": "left", "how": "moved"});
    let joined = json!({"state": "joined"});
    let mails = [
        ("m1", report_mail("done", "First result")),
        ("m2", report_mail_from("01WORKER", joined, "")),
        ("m3", report_mail_from("01WORKER", answered, "")),
        (
            "other",
            report_mail_from("01W2", json!({"state": "done"}), "Of another"),
        ),
        ("m4", report_mail("failed", "Second result")),
        ("m5", plain_mail("01WORKER", "A question")),
        ("m6", report_mail_from("01WORKER", left, "")),
    ];
    for (mail_id, mail) in &mails {
        keep(&c, &id, mail_id, mail);
    }
    let left_over = ["m2", "m3", "other", "m4", "m5", "m6"];
    assert_eq!(stored_mail(&c, &id), left_over);

    c.restart();
    assert_eq!(stored_mail(&c, &id), left_over);
    let again = send_mail(&c, &id, "m5", &mails[5].1);
    assert_eq!(again, kept("m5", "ended"));
    resume(&c, &id);
    tell(&c, &id, "Go on");
    wait_until("the message", || !users_items(&c, &id).is_empty());
    let expected: Vec<&Value> = mails[1..].iter().map(|(_, mail)| mail).collect();
    assert_eq!(json!(users_items(&c, &id)[0]["notes"]), json!(expected));
    assert_eq!(stored_mail(&c, &id), Vec::<String>::new());
}

#[test]
fn kept_ones_go_with_the_next() {
    let (c, agent) = team_core();
    let id = quiet(&c, &agent);
    let mut socket = connect(&c);
    let (result, letter) = (
        report_mail("done", "All good"),
        plain_mail("01W2", "A question"),
    );
    let notes = json!([result, letter]);
    let picture = add_picture(&c);
    let nexts = [
        ("prompts", json!({"text": "Just text"}), "Just text"),
        (
            "prompts",
            json!({"text": "With a picture", "pictures": [picture]}),
            "With a picture",
        ),
        (
            "team/mail",
            json!({"id": "next", "mail": plain_mail("01W3", "By letter"), "wake": true,
                   "start": false}),
            "By letter",
        ),
    ];
    for (n, (path, body, text)) in nexts.iter().enumerate() {
        keep(&c, &id, &format!("one {n}"), &result);
        keep(&c, &id, &format!("two {n}"), &letter);
        let before = calls_named(&c, "prompt").len();
        let r = post(&c, &id, path, body);
        assert!(r.status < 300, "{}", r.body);
        let events = until(&mut socket, |e| e["type"] == "session.user_message");
        let queued = events.iter().find(|e| e["type"] == "session.prompt_queued");
        for shown in [&queued.unwrap()["data"], &events.last().unwrap()["data"]] {
            assert_eq!((&shown["text"], &shown["notes"]), (&json!(text), &notes));
        }
        wait_until("the end of the turn", || {
            listed(&c, &id)["turnRunning"] == false
        });
        let item = users_items(&c, &id).pop().unwrap();
        assert_eq!((&item["text"], &item["notes"]), (&json!(text), &notes));
        let given = calls_named(&c, "prompt").split_off(before);
        assert_eq!(given.len(), 1);
        let given = given[0]["text"].as_str().unwrap();
        assert!(
            given.contains("All good") && given.contains("A question"),
            "{given}"
        );
        assert_eq!(stored_mail(&c, &id), Vec::<String>::new());
    }
    keep(&c, &id, "waits", &letter);
    let before = calls_named(&c, "prompt").len();
    tell(&c, &id, "/my-skill args");
    let events = until(&mut socket, |e| e["type"] == "session.user_message");
    assert_eq!(events.last().unwrap()["data"].get("notes"), None);
    assert!(
        events
            .iter()
            .all(|e| e["data"]["id"] != "waits" || e["data"]["state"] == "kept")
    );
    assert_eq!(stored_mail(&c, &id), ["waits"]);
    assert_eq!(send_mail(&c, &id, "waits", &letter), kept("waits", "later"));
    tell(&c, &id, "Go on");
    told_until(&mut socket, &over("waits", "done"));
    let given_since = calls_named(&c, "prompt").split_off(before);
    assert_eq!(given_since.len(), 2);
    assert_eq!(given_since[0]["text"], "/my-skill args");
    let with_letter = given_since[1]["text"].as_str().unwrap();
    assert!(with_letter.contains("A question"), "{with_letter}");
    assert_eq!(stored_mail(&c, &id), Vec::<String>::new());

    keep(&c, &id, "goes", &letter);
    send_mail(&c, &id, "slash", &plain_mail("01W3", "/not-a-skill"));
    told_until(&mut socket, &over("goes", "done"));

    tell(&c, &id, "Nothing kept");
    let events = until(&mut socket, |e| e["data"]["text"] == "Nothing kept");
    assert_eq!(events.last().unwrap()["data"].get("notes"), None);
}

#[test]
fn a_dropped_message_leaves_what_it_carried() {
    let (c, agent) = team_core();
    let never = json!({"addPrompts": [{"read": "never"}]});
    write_script(&c, asking_script(json!([]), never));
    let id = waiting_for_an_answer(&c, &agent);
    keep(&c, &id, "m1", &plain_mail("01W1", "Do not lose me"));
    let mut socket = connect(&c);
    tell(&c, &id, "Dropped by the Stop");
    stop(&c, &id);
    let last = kept("m1", "stopped");
    let told = told_until(&mut socket, &last);
    assert_eq!(told[told.len() - 2..], [status("m1", "waiting"), last]);
    assert_eq!(stored_mail(&c, &id), ["m1"]);

    wait_until("the end of the turn", || {
        listed(&c, &id)["turnRunning"] == false
    });
    let compact = json!({"name": "compact"});
    assert_eq!(post(&c, &id, "commands", &compact).status, 202);
    until(&mut socket, |e| e["type"] == "session.compact_ended");
    assert_eq!(stored_mail(&c, &id), ["m1"]);
    assert_eq!(given(&c, "Do not lose me"), 1);

    wait_until("the end of the command", || {
        listed(&c, &id)["turnRunning"] == false
    });
    let refuses = json!({"prompts": [{"error": {"kind": "rejected", "message": "busy"}}]});
    write_script(&c, new_script(refuses));
    let refused = post(&c, &id, "prompts", &json!({"text": "Refused"}));
    assert_eq!(refused.status, 424, "{}", refused.body);
    assert_eq!(stored_mail(&c, &id), ["m1"]);

    write_script(&c, script());
    tell(&c, &id, "At last");
    told_until(&mut socket, &over("m1", "done"));
    assert_eq!(given(&c, "Do not lose me"), 3);
    assert_eq!(stored_mail(&c, &id), Vec::<String>::new());
}

#[test]
fn a_request_cut_off_by_a_restart_is_gone() {
    let (mut c, agent) = team_core();
    let never = json!({"addPrompts": [{"read": "never"}]});
    write_script(&c, asking_script(json!([]), never));
    let id = waiting_for_an_answer(&c, &agent);
    for (mail_id, mail) in [
        ("asks", asks("asks")),
        ("letter", plain_mail("01W1", "A question")),
        ("reminder", asks("reminder")),
    ] {
        assert_eq!(
            send_mail(&c, &id, mail_id, &mail),
            status(mail_id, "waiting")
        );
    }
    assert_eq!(stored_mail(&c, &id), ["asks", "letter", "reminder"]);
    c.restart();
    assert_eq!(stored_mail(&c, &id), ["letter"]);
}

#[test]
fn a_report_without_text_gives_no_title() {
    let (c, agent) = team_core();
    let id = quiet(&c, &agent);
    let mut socket = connect(&c);
    send_mail(&c, &id, "m1", &asks("asks"));
    told_until(&mut socket, &over("m1", "done"));
    assert_eq!(listed(&c, &id)["title"], "");
    tell(&c, &id, "Ship version two");
    wait_until("the title", || {
        listed(&c, &id)["title"] == "Ship version two"
    });
}

#[test]
fn a_failed_turn_leaves_mail_for_later_not_for_the_end() {
    let (c, agent) = team_core();
    let deferred = ev("prompt_deferred", json!({"promptId": "p2"}));
    let steps = json!([deferred, turn_failed("no network")]);
    let never = json!({"addPrompts": [{"read": "never"}]});
    write_script(&c, asking_script(steps, never));
    let mut socket = connect(&c);
    let id = waiting_for_an_answer(&c, &agent);
    send_mail(&c, &id, "m1", &plain_mail("01W1", "A question"));
    allow(&c, &id);
    let told = told_until(&mut socket, &kept("m1", "later"));
    assert_eq!(told, [status("m1", "waiting"), kept("m1", "later")]);
    wait_until("the end of the turn", || {
        listed(&c, &id)["turnRunning"] == false
    });
    assert_eq!(listed(&c, &id)["state"], "running");
    end(&c, &id);
    let again = send_mail(&c, &id, "m1", &plain_mail("01W1", "A question"));
    assert_eq!(again, kept("m1", "ended"));
}

fn news(event: HubEvent) -> String {
    let news = HubNews {
        event,
        schedules: false,
        unanswered: false,
        idle: false,
    };
    Mail::from_hub("TEST-PC", news).to_prompt()
}

fn ask_to_stop(c: &TestCore) {
    c.rt.block_on(c.state().sessions.ask_to_stop());
}

fn is_told_to_go_on(c: &TestCore, id: &str) -> bool {
    let of_agent = listed(c, id)["agentSessionId"].clone();
    c.rt.block_on(c.state().sessions.go_on());
    items(c, id);
    let go_on = news(HubEvent::NotUpdated);
    calls(c)
        .iter()
        .any(|call| call["agentSessionId"] == of_agent && call["text"] == go_on)
}

#[test]
fn the_hubs_own_message_carries_no_mail() {
    let (c, agent) = team_core();
    let never = json!({"addPrompts": [{"read": "never"}]});
    write_script(&c, asking_script(json!([]), never));
    let id = waiting_for_an_answer(&c, &agent);
    let letter = plain_mail("01W1", "New work");
    keep(&c, &id, "m1", &letter);
    ask_to_stop(&c);
    wait_until("the message of the Hub", || {
        calls_named(&c, "add_prompt").len() == 1
    });
    let told = calls_named(&c, "add_prompt");
    assert_eq!(told[0]["text"], news(HubEvent::Stop));
    assert_eq!(stored_mail(&c, &id), ["m1"]);
    assert_eq!(send_mail(&c, &id, "m1", &letter), kept("m1", "later"));

    tell(&c, &id, "Go on");
    let told = calls_named(&c, "add_prompt");
    assert_eq!(told.len(), 2);
    let next = told[1]["text"].as_str().unwrap();
    assert!(next.contains("New work"), "{next}");
}

fn asked_then_stopped_by_the_lead(c: &TestCore, agent: &str, interrupt: Value) -> String {
    let rest = json!({"interrupt": interrupt, "addPrompts": [{"read": "never"}]});
    write_script(c, asking_script(json!([]), rest));
    let id = waiting_for_an_answer(c, agent);
    ok(&put_lead(c, &id, &member("01LEADA", "Ship v1")));
    send_mail(
        c,
        &id,
        &format!("before {id}"),
        &plain_mail("01W1", "Before"),
    );
    ask_to_stop(c);
    let r = post(c, &id, "team/stop", &json!({}));
    assert_eq!(r.status, 202, "{}", r.body);
    id
}

#[test]
fn who_writes_after_the_leads_stop_decides_whether_it_goes_on() {
    let (c, agent) = team_core();
    let id = asked_then_stopped_by_the_lead(&c, &agent, json!({}));
    assert!(!is_told_to_go_on(&c, &id));

    let id = asked_then_stopped_by_the_lead(&c, &agent, json!({}));
    send_mail(&c, &id, "after", &plain_mail("01W1", "Go on"));
    assert!(is_told_to_go_on(&c, &id));

    let asks_again = json!({"endTurn": false, "steps": [request("q2")]});
    for (reason, goes_on) in [("Use a copy", true), ("", false)] {
        let id = asked_then_stopped_by_the_lead(&c, &agent, asks_again.clone());
        wait_until("the next request", || requests(&c, &id) == ["g1-q2"]);
        let from = peer("01LEADA", "Ship v1");
        let refusal = json!({"requestId": "g1-q2", "refuse": reason, "from": from});
        ok(&post(&c, &id, "team/answer", &refusal));
        assert_eq!(is_told_to_go_on(&c, &id), goes_on, "{reason:?}");
    }

    let drops = json!({"unread": "defer", "endTurn": false,
                       "steps": [dropped("p2"), turn_done()]});
    let before = given(&c, "Before");
    let id = asked_then_stopped_by_the_lead(&c, &agent, drops);
    wait_until("the mail to be given again", || {
        given(&c, "Before") == before + 2
    });
    assert!(!is_told_to_go_on(&c, &id));
}

#[test]
fn one_the_lead_ends_is_not_waited_for() {
    let (c, agent) = team_core();
    let stays = json!({"close": {"exit": false}, "addPrompts": [{"read": "never"}]});
    write_script(&c, asking_script(json!([]), stays));
    let id = waiting_for_an_answer(&c, &agent);
    ask_to_stop(&c);
    let waiting = c.state().sessions.waiting();
    assert_eq!(waiting.borrow().len(), 1);
    assert_eq!(post(&c, &id, "team/end", &json!({})).status, 202);
    assert!(waiting.borrow().is_empty());
}
