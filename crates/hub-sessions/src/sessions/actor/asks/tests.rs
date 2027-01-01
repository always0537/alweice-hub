use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use super::HandedBy;
use crate::sessions::live::tests::{delay, request, subscribe, turn_done};
use crate::sessions::tests::team::{
    Rig, member, new_script, prompt_rules, until_event, wait_until,
};
use crate::sessions::{Notice, NoticeKind, SessionError};

impl Rig {
    pub(crate) async fn ask(&self, id: &str, request: &str) {
        self.tell(id, "ask").await;
        wait_until("the request", async || self.requests(id).await == [request]).await;
    }

    pub(crate) async fn asks(&self, id: &str) -> Value {
        self.listed(id).await["asks"].take()
    }

    pub(crate) async fn asking_worker(&self) -> String {
        let id = self.worker().await;
        self.ask(&id, "g1-q1").await;
        id
    }

    async fn hand(
        &self,
        id: &str,
        request: &str,
        by: HandedBy,
        note: Option<&str>,
    ) -> Result<(), SessionError> {
        let note = note.map(str::to_string);
        self.sessions.hand_to_user(id, request, by, note).await
    }

    async fn place(&self, id: &str, lead: &Value) {
        self.put_lead(id, lead).await.unwrap();
    }

    async fn stop_turn(&self, id: &str) {
        self.stop(id).await;
        self.wait_idle(id).await;
    }

    async fn times_the_user_is_needed(
        &self,
        id: &str,
        notices: &mut UnboundedReceiver<Notice>,
    ) -> usize {
        self.items(id).await;
        let mut times = 0;
        while let Ok(notice) = notices.try_recv() {
            times += usize::from(notice.session == id && notice.kind == NoticeKind::NeedsYou);
        }
        times
    }
}

fn asking_rig() -> (Rig, UnboundedReceiver<Notice>) {
    let (sender, notices) = unbounded_channel();
    let rig = Rig::with(|sessions| sessions.with_notices(sender));
    let mut rules = prompt_rules(&[
        ("ask", json!([request("q1")])),
        ("end", json!([request("q1"), delay(100), turn_done()])),
        ("", json!([turn_done()])),
    ]);
    rules["answers"] = json!([{"steps": [turn_done()]}]);
    rig.write_script(new_script(rules));
    (rig, notices)
}

fn ask_to_lead() -> Value {
    json!({
        "requestId": "g1-q1", "to": "lead", "by": null, "note": null,
        "request": request("g1-q1")["data"], "outcome": null,
    })
}

fn ask_to_user(by: &str, note: Value) -> Value {
    let mut ask = ask_to_lead();
    ask["to"] = json!("user");
    ask["by"] = json!(by);
    ask["note"] = note;
    ask
}

#[tokio::test(start_paused = true)]
async fn a_workers_request_waits_for_its_lead() {
    let (rig, mut notices) = asking_rig();
    let mut sub = subscribe(&rig.sessions).await;
    let mut patched = async |asks: Value| {
        until_event(&mut sub, |e| {
            e["type"] == "session.patch" && e["data"]["asks"] == asks
        })
        .await;
    };
    let id = rig.asking_worker().await;
    assert_eq!(rig.asks(&id).await, json!([ask_to_lead()]));
    patched(json!([ask_to_lead()])).await;
    rig.answer(&id, "g1-q1", "allow").await.unwrap();
    patched(json!([])).await;
    assert_eq!(rig.asks(&id).await, json!([]));

    rig.ask(&id, "g1-q1").await;
    patched(json!([ask_to_lead()])).await;
    rig.stop_turn(&id).await;
    patched(json!([])).await;
    rig.tell(&id, "end").await;
    patched(json!([ask_to_lead()])).await;
    patched(json!([])).await;
    assert_eq!(rig.times_the_user_is_needed(&id, &mut notices).await, 0);
}

#[tokio::test(start_paused = true)]
async fn a_session_without_a_lead_asks_as_before() {
    let (rig, mut notices) = asking_rig();
    let id = rig.quiet().await;
    rig.ask(&id, "g1-q1").await;
    assert_eq!(rig.asks(&id).await, json!([]));
    assert_eq!(rig.times_the_user_is_needed(&id, &mut notices).await, 1);
}

#[tokio::test(start_paused = true)]
async fn handing_a_request_to_the_user() {
    let (rig, mut notices) = asking_rig();
    let id = rig.asking_worker().await;
    let note = "This deletes data. Is that OK?";
    let handed = rig.hand(&id, "g1-q1", HandedBy::Lead, Some(note)).await;
    assert_eq!(handed, Ok(()));
    let shown = json!([ask_to_user("lead", json!(note))]);
    assert_eq!(rig.asks(&id).await, shown);
    let again = rig.hand(&id, "g1-q1", HandedBy::Hub, None).await;
    assert_eq!(again, Ok(()));
    assert_eq!(rig.asks(&id).await, shown);
    assert_eq!(rig.times_the_user_is_needed(&id, &mut notices).await, 0);

    let missing = rig.hand(&id, "g1-q9", HandedBy::Lead, None).await;
    assert_eq!(missing, Err(SessionError::RequestNotFound));
    let lead = rig.quiet().await;
    rig.ask(&lead, "g1-q1").await;
    let refused = rig.hand(&lead, "g1-q1", HandedBy::Lead, None).await;
    assert_eq!(refused, Err(SessionError::NotAWorker));

    rig.answer(&id, "g1-q1", "allow").await.unwrap();
    wait_until("the outcome", async || {
        rig.asks(&id).await[0]["outcome"] != Value::Null
    })
    .await;
    let outcome = json!({"label": "Allow", "by": "user"});
    assert_eq!(rig.asks(&id).await[0]["outcome"], outcome);
    let late = rig.hand(&id, "g1-q1", HandedBy::Lead, None).await;
    assert_eq!(late, Err(SessionError::AlreadyAnswered));
    rig.end(&id).await;
    assert_eq!(rig.asks(&id).await, json!([]));
}

#[tokio::test(start_paused = true)]
async fn a_request_handed_over_ends_with_the_turn_or_its_answer() {
    let (rig, mut notices) = asking_rig();
    let id = rig.asking_worker().await;
    let handed = rig.hand(&id, "g1-q1", HandedBy::Lead, None).await;
    assert_eq!(handed, Ok(()));
    rig.stop_turn(&id).await;
    let outcome = json!({"label": null, "by": null});
    assert_eq!(rig.asks(&id).await[0]["outcome"], outcome);

    let id = rig.asking_worker().await;
    let handed = rig.hand(&id, "g1-q1", HandedBy::Hub, None).await;
    assert_eq!(handed, Ok(()));
    let shown = json!([ask_to_user("hub", Value::Null)]);
    assert_eq!(rig.asks(&id).await, shown);
    assert_eq!(rig.times_the_user_is_needed(&id, &mut notices).await, 1);
    rig.answer(&id, "g1-q1", "allow").await.unwrap();
    wait_until("the ask to go", async || rig.asks(&id).await == json!([])).await;
}

#[tokio::test(start_paused = true)]
async fn moving_changes_whom_it_waits_for() {
    let (rig, mut notices) = asking_rig();
    let id = rig.quiet().await;
    rig.ask(&id, "g1-q1").await;
    assert_eq!(rig.times_the_user_is_needed(&id, &mut notices).await, 1);
    let (one, two) = (member("01LEADA", "Ship v1"), member("01LEADB", "Ship v2"));
    rig.place(&id, &one).await;
    assert_eq!(rig.asks(&id).await, json!([ask_to_lead()]));
    let handed = rig.hand(&id, "g1-q1", HandedBy::Lead, None).await;
    assert_eq!(handed, Ok(()));
    rig.place(&id, &one).await;
    let shown = json!([ask_to_user("lead", Value::Null)]);
    assert_eq!(rig.asks(&id).await, shown);
    rig.place(&id, &two).await;
    assert_eq!(rig.asks(&id).await, json!([ask_to_lead()]));
    assert_eq!(rig.times_the_user_is_needed(&id, &mut notices).await, 0);
    rig.place(&id, &Value::Null).await;
    assert_eq!(rig.asks(&id).await, json!([]));
    assert_eq!(rig.requests(&id).await, ["g1-q1"]);
    assert_eq!(rig.times_the_user_is_needed(&id, &mut notices).await, 1);
}
