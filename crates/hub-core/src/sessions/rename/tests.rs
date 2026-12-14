use serde_json::{Value, json};

use super::{MAX_GRAPHEMES, graphemes, normalize};
use crate::sessions::db::{self, TitleTime};
use crate::sessions::live::tests::{
    ev, kinds, live, subscribe, sync, turn_done, until, until_kind,
};
use crate::sessions::tests::{Fixture, S1, START};
use crate::sessions::{SessionError, Subscription};

#[test]
fn normalize_turns_line_breaks_into_spaces() {
    assert_eq!(normalize("a\r\nb"), "a b");
    for raw in [
        "a\rb",
        "a\nb",
        "a\u{0B}b",
        "a\u{0C}b",
        "a\u{85}b",
        "a\u{2028}b",
        "a\u{2029}b",
    ] {
        assert_eq!(normalize(raw), "a b", "{raw:?}");
    }
    assert_eq!(normalize("a\n\nb"), "a  b");
}

#[test]
fn normalize_turns_control_characters_into_spaces() {
    for raw in ["a\tb", "a\u{07}b", "a\u{1B}b"] {
        assert_eq!(normalize(raw), "a b", "{raw:?}");
    }
}

#[test]
fn normalize_trims_unicode_white_space() {
    assert_eq!(normalize("  x \u{3000}"), "x");
    assert_eq!(normalize("\u{A0}x\n"), "x");
    assert_eq!(normalize("a  b"), "a  b");
    assert_eq!(normalize("\u{FEFF}x"), "\u{FEFF}x");
}

#[test]
fn names_are_counted_in_graphemes() {
    assert_eq!(graphemes("👨‍👩‍👧"), 1);
    assert_eq!(graphemes("e\u{301}"), 1);
    assert_eq!(graphemes("中"), 1);
    assert!(graphemes(&"中".repeat(200)) <= MAX_GRAPHEMES);
    assert!(graphemes(&"中".repeat(201)) > MAX_GRAPHEMES);
    assert!(graphemes(&"👨‍👩‍👧".repeat(200)) <= MAX_GRAPHEMES);
}

/// `(title, updated_at, title_by_user)` of a session as the database holds it.
pub(crate) fn stored(fx: &Fixture, id: &str) -> (String, i64, i64) {
    fx.conn()
        .query_row(
            "SELECT title, updated_at, title_by_user FROM sessions WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
}

/// Marks the session's name as one the user gave.
fn set_by_user(fx: &Fixture, id: &str) {
    fx.conn()
        .execute("UPDATE sessions SET title_by_user = 1 WHERE id = ?1", [id])
        .unwrap();
}

#[test]
fn take_title_follows_the_table() {
    let fx = Fixture::new();
    let mut conn = fx.conn();
    let mut take = |id: &str, title: Option<&str>, by_user: bool, time: TitleTime| {
        db::take_title(&mut conn, id, title, by_user, time).map(|(row, written)| {
            assert_eq!(row.id, id);
            written
        })
    };
    let now = TitleTime::NowIfTaken(START + 5);

    // Not the user's name: a new title is taken, and the user's marks the name as theirs.
    fx.add_row("01A", &fx.ok, S1, "X", START);
    assert_eq!(take("01A", Some("Y"), false, now), Ok(true));
    assert_eq!(stored(&fx, "01A"), ("Y".into(), START + 5, 0));
    assert_eq!(
        take("01A", Some("Z"), true, TitleTime::NowIfTaken(START + 6)),
        Ok(true)
    );
    assert_eq!(stored(&fx, "01A"), ("Z".into(), START + 6, 1));

    // The user's name: a title made up by the agent is not taken; the user's is.
    assert_eq!(
        take("01A", Some("W"), false, TitleTime::NowIfTaken(START + 7)),
        Ok(false)
    );
    assert_eq!(stored(&fx, "01A"), ("Z".into(), START + 6, 1));
    assert_eq!(
        take("01A", Some("V"), true, TitleTime::NowIfTaken(START + 8)),
        Ok(true)
    );
    assert_eq!(stored(&fx, "01A"), ("V".into(), START + 8, 1));
    // The same title again: nothing is written.
    assert_eq!(
        take("01A", Some("V"), true, TitleTime::NowIfTaken(START + 9)),
        Ok(false)
    );
    assert_eq!(stored(&fx, "01A"), ("V".into(), START + 8, 1));

    // The same title, now by the user: only the mark is set.
    fx.add_row("01B", &fx.ok, "s-b", "X", START);
    assert_eq!(
        take("01B", Some("X"), false, TitleTime::NowIfTaken(START + 9)),
        Ok(false)
    );
    assert_eq!(stored(&fx, "01B"), ("X".into(), START, 0));
    assert_eq!(
        take("01B", Some("X"), true, TitleTime::NowIfTaken(START + 9)),
        Ok(false)
    );
    assert_eq!(stored(&fx, "01B"), ("X".into(), START, 1));

    // No title, or an empty one: never taken, not even as the user's; the record's time is.
    fx.add_row("01C", &fx.ok, "s-c", "X", START);
    for title in [None, Some("")] {
        assert_eq!(take("01C", title, true, now), Ok(false));
        assert_eq!(stored(&fx, "01C"), ("X".into(), START, 0));
    }
    assert_eq!(
        take("01C", None, true, TitleTime::FromRecord(Some(START + 3))),
        Ok(true)
    );
    assert_eq!(stored(&fx, "01C"), ("X".into(), START + 3, 0));
    // Read again: the time of the record is written whether the title is taken or not.
    set_by_user(&fx, "01C");
    assert_eq!(
        take(
            "01C",
            Some("Agent"),
            false,
            TitleTime::FromRecord(Some(START + 4))
        ),
        Ok(true)
    );
    assert_eq!(stored(&fx, "01C"), ("X".into(), START + 4, 1));
    assert_eq!(
        take(
            "01C",
            Some("X"),
            false,
            TitleTime::FromRecord(Some(START + 4))
        ),
        Ok(false)
    );

    assert_eq!(
        take("nope", Some("Y"), true, now),
        Err(SessionError::SessionNotFound)
    );
}

/// A script whose prompts each play the rule matching their text.
fn titled(rules: Value) -> Value {
    live(json!({"agentSessionId": null}), json!({ "prompts": rules }))
}

fn title(text: &str, by_user: bool) -> Value {
    ev("title", json!({"title": text, "byUser": by_user}))
}

/// The messages up to the `session.title` of session `id` that carries `text`.
async fn until_title(sub: &mut Subscription, id: &str, text: &str) -> Vec<Value> {
    until(sub, "session.title", |e| {
        e["session"] == id && e["data"]["title"] == text
    })
    .await
}

/// Creates a session titled `first` and waits for its first turn to end.
async fn created(
    fx: &Fixture,
    sessions: &crate::sessions::Sessions,
    sub: &mut Subscription,
    first: &str,
) -> String {
    let id = fx.create(sessions, first).await;
    until(sub, "session.updated", |e| e["session"] == id.as_str()).await;
    id
}

fn updates_of<'a>(events: &'a [Value], id: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|e| e["type"] == "session.updated" && e["session"] == id)
        .collect()
}

#[tokio::test]
async fn same_title_by_the_user_only_sets_the_flag() {
    let fx = Fixture::new();
    // The turn never ends: only the titles touch the session.
    fx.write_script(titled(json!([
        {"match": "go", "steps": [title("X", true), title("Other", false)]},
    ])));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = created(&fx, &sessions, &mut sub, "X").await;
    assert_eq!(stored(&fx, &id), ("X".into(), START, 0));
    fx.clock.advance(10);
    sessions.prompt(&id, "go").await.unwrap();
    let events = until_title(&mut sub, &id, "Other").await;
    sync(&sessions, &id).await;
    assert_eq!(stored(&fx, &id), ("X".into(), START, 1));
    let mut events = events;
    events.extend(crate::sessions::live::tests::ready_now(&mut sub).await);
    assert!(updates_of(&events, &id).is_empty(), "{:?}", kinds(&events));
}

#[tokio::test]
async fn live_titles_respect_the_users_name() {
    let fx = Fixture::new();
    fx.write_script(titled(json!([
        {"match": "go", "steps": [title("Agent", false)]},
    ])));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;

    // The user's name: the agent's title is forwarded, not taken.
    let named = created(&fx, &sessions, &mut sub, "Mine").await;
    set_by_user(&fx, &named);
    fx.clock.advance(10);
    sessions.prompt(&named, "go").await.unwrap();
    let mut events = until_title(&mut sub, &named, "Agent").await;
    sync(&sessions, &named).await;
    events.extend(crate::sessions::live::tests::ready_now(&mut sub).await);
    assert_eq!(stored(&fx, &named), ("Mine".into(), START, 1));
    assert!(
        updates_of(&events, &named).is_empty(),
        "{:?}",
        kinds(&events)
    );

    // Not the user's name: taken, at the time of now.
    let other = created(&fx, &sessions, &mut sub, "Theirs").await;
    fx.clock.advance(10);
    sessions.prompt(&other, "go").await.unwrap();
    let events = until(&mut sub, "session.updated", |e| {
        e["session"] == other.as_str()
    })
    .await;
    assert!(kinds(&events).contains(&"session.title"));
    let updated = events.last().unwrap();
    assert_eq!(updated["data"]["title"], "Agent");
    assert_eq!(updated["data"]["updatedAt"], START + 20);
    assert_eq!(stored(&fx, &other), ("Agent".into(), START + 20, 0));
}

#[tokio::test]
async fn live_user_titles_replace_the_name() {
    let fx = Fixture::new();
    fx.write_script(titled(json!([
        {"match": "go", "steps": [title("Renamed", true)]},
    ])));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = created(&fx, &sessions, &mut sub, "Mine").await;
    set_by_user(&fx, &id);
    fx.clock.advance(10);
    sessions.prompt(&id, "go").await.unwrap();
    let events = until(&mut sub, "session.updated", |e| e["session"] == id.as_str()).await;
    let updated = events.last().unwrap();
    assert_eq!(updated["data"]["title"], "Renamed");
    assert_eq!(updated["data"]["updatedAt"], START + 10);
    assert_eq!(stored(&fx, &id), ("Renamed".into(), START + 10, 1));
}

#[tokio::test]
async fn reread_respects_the_users_name() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "Mine", 100);
    set_by_user(&fx, "01A");
    let history = |title: &str, by_user: bool, at: i64| json!({"history": {S1: {"items": [], "title": title, "titleByUser": by_user, "updatedAt": at}}});
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;

    // A title the agent made up: the name stays, the record's time is written.
    fx.write_script(history("Agent", false, 200));
    let view = sessions.items("01A").await.unwrap();
    assert_eq!(
        (view.session.title.as_str(), view.session.updated_at),
        ("Mine", 200)
    );
    assert_eq!(stored(&fx, "01A"), ("Mine".into(), 200, 1));
    let events = until_kind(&mut sub, "session.updated").await;
    assert_eq!(
        events.last().unwrap()["data"],
        serde_json::to_value(&view.session).unwrap()
    );

    // A name the user gave in the agent: taken.
    fx.write_script(history("Theirs", true, 200));
    let view = sessions.items("01A").await.unwrap();
    assert_eq!(view.session.title, "Theirs");
    assert_eq!(stored(&fx, "01A"), ("Theirs".into(), 200, 1));
    let events = until_kind(&mut sub, "session.updated").await;
    assert_eq!(events.last().unwrap()["data"]["title"], "Theirs");

    // Nothing new: nothing written, nothing sent.
    let view = sessions.items("01A").await.unwrap();
    assert_eq!(view.session.title, "Theirs");
    let events = crate::sessions::live::tests::ready_now(&mut sub).await;
    assert!(
        updates_of(&events, "01A").is_empty(),
        "{:?}",
        kinds(&events)
    );
}

#[tokio::test]
async fn first_prompt_keeps_a_renamed_name() {
    let fx = Fixture::new();
    fx.write_script(titled(json!([{"steps": [turn_done()]}])));
    let sessions = fx.open();
    let named = fx.create(&sessions, "").await;
    sessions.rename(&named, "Named").await.unwrap();
    sessions.prompt(&named, "First real").await.unwrap();
    assert_eq!(stored(&fx, &named).0, "Named");

    let untitled = fx.create(&sessions, "").await;
    sessions
        .prompt(&untitled, "First real\nmore")
        .await
        .unwrap();
    assert_eq!(stored(&fx, &untitled).0, "First real");
}

#[tokio::test]
async fn rename_sends_session_updated() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "Old", START);
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    fx.clock.advance(10);
    let view = sessions.rename("01A", "New").await.unwrap();
    assert_eq!((view.title.as_str(), view.updated_at), ("New", START + 10));
    // Sent before `rename` returned.
    let events = crate::sessions::live::tests::ready_now(&mut sub).await;
    let updates = updates_of(&events, "01A");
    assert_eq!(updates.len(), 1, "{:?}", kinds(&events));
    assert_eq!(updates[0]["data"], serde_json::to_value(&view).unwrap());
    assert_eq!(stored(&fx, "01A"), ("New".into(), START + 10, 1));

    // The same name: nothing is written or sent.
    fx.clock.advance(10);
    let again = sessions.rename("01A", "New").await.unwrap();
    assert_eq!(again, view);
    let events = crate::sessions::live::tests::ready_now(&mut sub).await;
    assert!(
        updates_of(&events, "01A").is_empty(),
        "{:?}",
        kinds(&events)
    );

    assert_eq!(
        sessions.rename("nope", "New").await,
        Err(SessionError::SessionNotFound)
    );
}

#[tokio::test]
async fn push_reads_the_new_name() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "Old", START);
    let sessions = fx.open();
    sessions.rename("01A", "New").await.unwrap();
    assert_eq!(
        sessions.title_of("01A").await.unwrap().as_deref(),
        Some("New")
    );
}
