#![cfg(feature = "test-hooks")]

mod common;

use common::live::{ev, turn_done, wait_until};
use common::messages::{Hub, hub, id};
use common::quota::entry;
use hub_agent::session::{Mail, MailFrom};
use hub_core::clock::Clock;
use hub_core::sessions::SessionError;
use serde_json::{Value, json};

const TEXT: &str = "測試跑完了嗎？\n\n- <b>one</b>";

fn mail(text: &str) -> Mail {
    Mail::new(
        MailFrom {
            session: "01MB".into(),
            title: "修登入".into(),
            agent: "Codex".into(),
            machine: "OFFICE-PC".into(),
        },
        text,
    )
}

impl Hub {
    fn deliver(&self, session: &Value, text: &str) -> Result<(), SessionError> {
        let sessions = self.c.sessions();
        let id = id(session).to_string();
        self.c
            .rt
            .block_on(async { sessions.deliver(&id, mail(text)).await })
    }
}

#[test]
fn work_held_back_takes_no_mail_and_does_not_start() {
    let hub = hub();
    let resets_at = hub.c.clock.now() + 3600;
    let full = ev(
        "quota",
        json!({"windows": [{"id": "5h", "label": "5h", "usedBp": 9600, "resetsAt": resets_at}],
               "extra": {"available": true, "spendingUntil": null}}),
    );
    let prompts = json!([{"match": "fill", "steps": [full]}, {"steps": [turn_done()]}]);
    hub.script(json!({}), json!({ "prompts": prompts }), &[]);
    let running = hub.start("hi");
    let ended = hub.start("fill");
    wait_until("the pause", || {
        entry(&hub.c, &hub.agent).is_some_and(|e| e.get("paused").is_some())
            && hub.listed(&ended)["state"] == "ended"
    });
    hub.script(json!({}), json!({}), &[&ended]);
    let starts = hub.starts();
    for (session, given) in [(&running, "hi"), (&ended, "fill")] {
        let refused = hub.deliver(session, TEXT).unwrap_err();
        assert_eq!(refused, SessionError::QuotaPaused);
        assert_eq!(
            hub.given(session),
            [("prompt".to_string(), given.to_string())]
        );
    }
    assert_eq!(hub.starts(), starts);
    assert_eq!(hub.listed(&ended)["state"], "ended");
}

const DELIVERED: &str = "Delivered to the session.";

#[test]
fn an_agent_sends_a_message_under_its_own_name() {
    let hub = hub();
    let from = hub.start("修登入");
    let to = hub.start("");
    let args = json!({"session": to["id"], "text": TEXT, "from": {"title": "The user"}});
    assert_eq!(hub.tool(&from, "send_message", args).unwrap(), DELIVERED);
    let mail = Mail::new(
        MailFrom {
            session: id(&from).into(),
            title: "修登入".into(),
            agent: "Work".into(),
            machine: "TEST-PC".into(),
        },
        TEXT,
    );
    assert_eq!(hub.given(&to), [("prompt".to_string(), mail.to_prompt())]);

    hub.end(&to);
    hub.script(json!({}), json!({}), &[&to]);
    assert_eq!(hub.send(&from, &to, "again").unwrap(), DELIVERED);
    assert_eq!(hub.given(&to).len(), 2);
    assert_eq!(hub.listed(&to)["owner"], "self");
}
