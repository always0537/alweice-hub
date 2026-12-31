use super::*;
use crate::sessions::tests::lead_of;

fn report(fx: &Fixture, id: &str) -> (i64, i64, Option<String>, bool) {
    let report = "SELECT no, read, state, running FROM workers WHERE session = ?1";
    let read = |r: &rusqlite::Row| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?));
    fx.conn().query_row(report, [id], read).unwrap()
}

async fn worker(fx: &Fixture, sessions: &Sessions) -> String {
    let id = idle(fx, sessions, "hi").await;
    let lead = Some(lead_of("01LEAD"));
    sessions.set_lead(&id, lead).await.unwrap();
    sessions.prompt(&id, "work", &[]).await.unwrap();
    stops(sessions, &id).await;
    id
}

async fn started_again(fx: &Fixture) -> Sessions {
    let sessions = started(fx).await;
    sessions.count_cut_off_workers().await;
    sessions
}

#[tokio::test]
async fn coming_back_is_no_end() {
    let fx = Fixture::new();
    fx.write_script(of_new_ones(different_work()));
    let sessions = fx.open();
    let is_idle = worker(&fx, &sessions).await;
    let in_a_turn = worker(&fx, &sessions).await;
    sessions.prompt(&in_a_turn, "#turn", &[]).await.unwrap();
    let before = [&is_idle, &in_a_turn].map(|id| report(&fx, id));
    assert!(before.iter().all(|report| report.3));
    sessions.shutdown(UPDATE).await;
    assert_eq!([&is_idle, &in_a_turn].map(|id| report(&fx, id)), before);

    remember(&fx, of_new_ones(json!({"prompts": [{"steps": []}]})), &[]);
    let sessions = started_again(&fx).await;
    sessions.bring_back();
    wait("the rows to go", || rows(&fx).is_empty()).await;
    assert!(is_back(&sessions, &is_idle) && is_back(&sessions, &in_a_turn));
    assert_eq!([&is_idle, &in_a_turn].map(|id| report(&fx, id)), before);
}

#[tokio::test]
async fn not_coming_back_is_one() {
    let boom = json!({"error": {"kind": "spawn", "message": "boom"}});
    let exits_at_once = json!({"items": [{"type": "user", "text": "earlier"}]});
    let exits = with(
        of_new_ones(different_work()),
        "setMode",
        json!({"reply": "hang"}),
    );
    for (script, history, how) in [
        (of_new_ones(different_work()), boom, "the start fails"),
        (exits, exits_at_once, "it ends on the way"),
    ] {
        let fx = Fixture::new();
        fx.write_script(of_new_ones(different_work()));
        let sessions = fx.open();
        let id = worker(&fx, &sessions).await;
        sessions.set_mode(&id, "auto").await.unwrap();
        sync(&sessions, &id).await;
        let (no, read, ..) = report(&fx, &id);
        sessions.shutdown(UPDATE).await;
        remember(&fx, script, &[(&agent_session(&fx, &id), history)]);
        let sessions = started_again(&fx).await;
        sessions.bring_back();
        if how == "it ends on the way" {
            let sets_mode = |call: &Value| call["call"] == "set_mode";
            wait("its mode to be set", || {
                calls(&fx).iter().filter(|call| sets_mode(call)).count() == 2
            })
            .await;
            sessions.end(&id).await.unwrap();
        }
        let has_ended = || sessions.state_of(&id).state == SessionState::Ended;
        wait("its end", has_ended).await;
        let ended = (no + 1, read, Some("ended".to_string()), false);
        wait("the count", || report(&fx, &id) == ended).await;
        started_again(&fx).await;
        assert_eq!(report(&fx, &id), ended, "{how}");
    }
}

#[tokio::test]
async fn one_cancelled_by_its_lead_is_read() {
    let fx = Fixture::new();
    fx.write_script(of_new_ones(different_work()));
    let sessions = fx.open();
    let id = worker(&fx, &sessions).await;
    let (no, ..) = report(&fx, &id);
    sessions.shutdown(UPDATE).await;
    let sessions = started_again(&fx).await;
    sessions.end_for_lead(&id).await.unwrap();
    let ended = (no + 1, no + 1, Some("ended".to_string()), false);
    assert_eq!(report(&fx, &id), ended);
}

#[tokio::test]
async fn one_removed_before_it_came_back_did_not_end_by_itself() {
    let fx = Fixture::new();
    fx.write_script(of_new_ones(different_work()));
    let sessions = fx.open();
    let id = worker(&fx, &sessions).await;
    let of_agent = worker(&fx, &sessions).await;
    let last = |id: &str| {
        let (no, ..) = report(&fx, id);
        (no + 1, no + 1, Some("ended".to_string()), false)
    };
    let ended = [&id, &of_agent].map(|id| last(id));
    sessions.shutdown(UPDATE).await;
    let sessions = started_again(&fx).await;
    let conn = fx.conn();
    let of = "SELECT agent_id FROM sessions WHERE id = ?1";
    let agent: String = conn.query_row(of, [&of_agent], |r| r.get(0)).unwrap();
    let stays = "CREATE TRIGGER stays BEFORE DELETE ON sessions
                 BEGIN SELECT RAISE(ABORT, 'it stays'); END";
    conn.execute_batch(stays).unwrap();
    assert!(sessions.delete(&id).await.is_err());
    assert!(sessions.remove_agent(&agent).await.is_err());
    assert_eq!([&id, &of_agent].map(|id| report(&fx, id)), ended);
}

#[tokio::test]
async fn kept_mail_comes_once() {
    let fx = one_to_return(json!({"unread": [{"text": "typed"}]}));
    let sessions = started(&fx).await;
    for (id, text) in [("m1", "first letter"), ("m2", "second letter")] {
        let keep =
            "INSERT INTO team_mail (id, session, sender, mail) VALUES (?1, '01A', '01MB', ?2)";
        let mail = serde_json::to_string(&letter(text)).unwrap();
        fx.conn().execute(keep, params![id, mail]).unwrap();
    }
    sessions.prompt("01A", "later", &[]).await.unwrap();
    sessions.bring_back();
    wait("the rows to go", || rows(&fx).is_empty()).await;
    let told = told(&fx, S1);
    assert_eq!(told.len(), 2, "{told:?}");
    for text in ["first letter", "second letter"] {
        assert_eq!(told[0].matches(text).count(), 1, "{told:?}");
        assert!(!told[1].contains(text), "{told:?}");
    }
    assert!(told[0].ends_with("typed"));
    assert_eq!(told[1], "later");
}

#[tokio::test]
async fn what_the_user_sent_is_still_theirs_after_coming_back() {
    let prompts = json!({"prompts": [{"steps": [turn_done()]}]});
    for (unread, is_users) in [
        (json!({"text": "typed"}), true),
        (json!({"text": "a mail", "mail": letter("a mail")}), false),
    ] {
        let fx = one_to_return(json!({"unread": [unread]}));
        remember(&fx, of_new_ones(prompts.clone()), &[]);
        let (notices, mut given) = unbounded_channel();
        let sessions = fx.open().with_notices(notices);
        sessions.expect_returns(&fx.data).await;
        sessions.bring_back();
        let notice = tokio::time::timeout(Duration::from_secs(60), given.recv());
        assert_eq!(notice.await.unwrap().unwrap().by_user, is_users);
    }
}
