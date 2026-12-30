//! Codex's saved items as a conversation's content, from what `thread/items/list` of Codex
//! 0.180.0 gave (`tests/fixtures/codex/history/`). Only paging and errors run a fake `codex`.

use std::path::{Path, PathBuf};

use hub_agent_base::adapters::testing::{
    AFTER_BUSY_MAIL, BUSY_MAIL, IDLE_MAIL, picture_line, read_mid_turn, team_prompts, user_items,
};
use hub_agent_base::session::{AgentCtx, DriverError, Item, ToolDiff, ToolKind};
use hub_agent_base::{AgentEnv, AgentKind};
use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::{content, page, read};
use crate::Codex;
use crate::server::ShortLived;

const ID: &str = "01a27250-adad-7470-b315-78e2f547426a";

fn cwd() -> &'static Path {
    Path::new("C:\\work\\proj")
}

fn fixture(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/codex/history")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The content made from one whole `thread/items/list` result.
fn content_of(result: Value) -> Vec<Item> {
    let (saved, next) = page(result).unwrap();
    assert_eq!(next, None);
    content(saved, cwd())
}

/// A short form of an item, for comparing a conversation's order.
fn brief(item: &Item) -> String {
    match item {
        Item::User {
            text,
            sent: true,
            mid_turn,
            pictures,
            mail: None,
            notes,
        } if notes.is_empty() => {
            let mid_turn = if *mid_turn { " mid-turn" } else { "" };
            let pictures = pictures.iter().map(|id| format!(" +{}", &id[..2]));
            format!("user{mid_turn}: {text}{}", pictures.collect::<String>())
        }
        Item::Assistant { text, .. } => format!("assistant: {text}"),
        Item::Tool {
            title, ok, output, ..
        } => format!("{title} | {ok:?} | {output:?}"),
        Item::Compaction { trigger, state } => format!("compaction {trigger:?} {state:?}"),
        other => format!("{other:?}"),
    }
}

fn briefs(items: &[Item]) -> Vec<String> {
    items.iter().map(brief).collect()
}

fn briefs_of(result: Value) -> Vec<String> {
    briefs(&content_of(result))
}

/// An entry of `thread/items/list` in turn `turn`.
fn entry(turn: &str, item: Value, started_at: Option<i64>) -> Value {
    json!({"turnId": turn, "item": item, "startedAtMs": started_at, "completedAtMs": started_at})
}

fn result_of(entries: Vec<Value>) -> Value {
    json!({"data": entries, "nextCursor": null})
}

fn says(id: &str, text: &str) -> Value {
    json!({"type": "agentMessage", "id": id, "text": text})
}

fn user(id: &str, content: Value) -> Value {
    json!({"type": "userMessage", "id": id, "clientId": null, "content": content})
}

fn picture() -> Value {
    json!({"type": "image", "url": "data:image/png;base64,AA=="})
}

fn text(text: &str) -> Value {
    json!({"type": "text", "text": text, "text_elements": []})
}

#[test]
fn history_edits_and_commands() {
    let items = content_of(fixture("edit.json"));
    let briefs = briefs(&items);
    assert!(briefs[0].starts_with("user: Use apply_patch"), "{briefs:?}");
    assert_eq!(
        briefs[1..],
        [
            "assistant: I’ll run the patches and shell commands in the order you specified.",
            "Edit notes.txt | Some(true) | None",
            "Edit notes.txt | Some(true) | None",
            "Run echo hello | Some(true) | Some(\"hello\\r\\n\")",
            "Run exit 3 | Some(false) | None",
            "Delete notes.txt | Some(true) | None",
            "assistant: DONE",
        ]
    );
    let diffs: Vec<&ToolDiff> = items
        .iter()
        .filter_map(|item| match item {
            Item::Tool { diff, .. } => diff.as_ref(),
            _ => None,
        })
        .collect();
    let diff = |old: Option<&str>, new: &str| ToolDiff {
        path: "C:\\work\\proj\\notes.txt".to_string(),
        old_text: old.map(str::to_string),
        new_text: new.to_string(),
    };
    assert_eq!(
        diffs,
        [
            &diff(None, "alpha\nbeta\n"),
            &diff(Some("alpha\nbeta\n"), "alpha\ngamma\n"),
            &diff(Some("alpha\ngamma\n"), ""),
        ]
    );
    let ids: Vec<Option<&str>> = items
        .iter()
        .filter_map(|item| match item {
            Item::Assistant { message_id, .. } => Some(message_id.as_deref()),
            _ => None,
        })
        .collect();
    assert_eq!(
        ids,
        [
            Some("msg_0b415ddb60693464016b2cc2a2b77487d0b35b2cacbcaed0ea"),
            Some("msg_0b415ddb60693464016b2cc2b98a4087d09744d75da551bca3"),
        ]
    );
}

#[test]
fn history_tools_and_pictures() {
    assert_eq!(
        briefs_of(fixture("mcp.json"))[2..4],
        [
            "probe: hub_echo | Some(true) | Some(\"echo: hi\")",
            "probe: hub_fail | Some(false) | Some(\"no\")",
        ]
    );
    assert_eq!(
        briefs_of(fixture("search.json"))[2],
        "Search rust serde_json preserve_order feature | Some(true) | None"
    );
    let items = content_of(fixture("picture.json"));
    let Item::Tool {
        title,
        kind,
        ok,
        picture: Some(picture),
        ..
    } = &items[2]
    else {
        panic!("{items:?}");
    };
    assert_eq!(
        (title.as_str(), *kind, *ok),
        ("Boxes", Some(ToolKind::Picture), Some(true))
    );
    assert_eq!(
        picture.id.as_deref(),
        Some("0123456789abcdef0123456789abcdef")
    );
}

#[test]
fn history_subagent() {
    let briefs = briefs_of(fixture("subagent.json"));
    let starts = [
        "user: Set a two-step plan",
        "assistant: I’ll set the two-step plan",
        "assistant: `update_plan` is unavailable",
        "Start subagent /root/pong | Some(true) | None",
        "Wait for subagents | Some(true) | None",
        "assistant: 1. Complete.",
        "assistant: DONE",
    ];
    assert_eq!(briefs.len(), starts.len(), "{briefs:?}");
    for (brief, start) in briefs.iter().zip(starts) {
        assert!(brief.starts_with(start), "{brief}");
    }
}

#[test]
fn history_compactions() {
    assert_eq!(
        briefs_of(fixture("compact.json")),
        [
            "user: Say ONE.",
            "assistant: ONE",
            "compaction Manual None",
            "user: Say TWO.",
            "assistant: TWO",
        ]
    );
    let auto = briefs_of(fixture("compact_auto.json"));
    assert_eq!(auto.len(), 7, "{auto:?}");
    assert_eq!(
        auto[4..],
        [
            "Run echo a | Some(true) | Some(\"a\\r\\n\")",
            "compaction Auto None",
            "assistant: DONE",
        ]
    );
    // Written by hand: the message comes after the compaction, and holds only a picture.
    assert_eq!(
        briefs_of(result_of(vec![
            entry("t1", json!({"type": "contextCompaction", "id": "c1"}), None),
            entry("t1", user("u1", json!([picture()])), None),
            entry("t1", says("m1", "ok"), None),
        ])),
        ["compaction Auto None", "assistant: ok"]
    );
}

const STEER_FIRST: &str = "user: Run this one shell command in the foreground and wait for it: \
                           echo begin; Start-Sleep -Seconds 15; echo end . Then say DONE.";
const FOREGROUND: &str =
    "assistant: I’ll run the command in the foreground and wait for it to finish.";
const STEER_COMMAND: &str = "Run echo begin; Start-Sleep -Seconds 15; echo end | Some(true) | \
                             Some(\"begin\\r\\nend\\r\\n\")";
const STEERED: &str = "user mid-turn: Also include the word APPLE in your answer.";

#[test]
fn history_orders_by_start() {
    assert_eq!(
        briefs_of(fixture("steer_command.json")),
        [
            STEER_FIRST,
            FOREGROUND,
            STEER_COMMAND,
            STEERED,
            "assistant: DONE APPLE",
        ]
    );
}

#[test]
fn history_without_times() {
    // Changed by hand: no times, as Codex 0.149.1 saved them.
    let mut result = fixture("steer_command.json");
    for one in result["data"].as_array_mut().unwrap() {
        one["startedAtMs"] = Value::Null;
        one["completedAtMs"] = Value::Null;
    }
    assert_eq!(
        briefs_of(result),
        [
            STEER_FIRST,
            FOREGROUND,
            STEERED,
            STEER_COMMAND,
            "assistant: DONE APPLE",
        ]
    );

    // Written by hand: some without a time.
    let one = |text: &str, at| entry("t1", says(text, text), at);
    assert_eq!(
        briefs_of(result_of(vec![
            one("first", None),
            one("late", Some(30)),
            one("after late", None),
            one("after that", None),
            one("early", Some(10)),
            one("after early", None),
        ])),
        [
            "assistant: first",
            "assistant: early",
            "assistant: after early",
            "assistant: late",
            "assistant: after late",
            "assistant: after that",
        ]
    );
}

#[test]
fn history_stopped_command() {
    let recorded = fixture("stop_like_hub.json");
    // Changed by hand: the stopped command saved only after the next turn's message.
    let mut late = recorded.clone();
    let data = late["data"].as_array_mut().unwrap();
    let command = data.remove(2);
    assert_eq!(command["item"]["type"], "commandExecution");
    data.insert(3, command);
    for result in [recorded, late] {
        let briefs = briefs_of(result);
        assert!(briefs[0].starts_with("user: Run this one"), "{briefs:?}");
        assert_eq!(
            briefs[1..],
            [
                FOREGROUND,
                "Run echo begin; Start-Sleep -Seconds 60; echo end | Some(false) | \
                 Some(\"begin\\r\\n\")",
                "user: Say TWO.",
                "assistant: TWO.",
            ]
        );
    }
}

#[test]
fn history_messages() {
    // Written by hand.
    let items = content_of(result_of(vec![
        entry("t1", user("u1", json!([picture()])), None),
        entry("t1", user("u2", json!([text("a")])), None),
        entry(
            "t1",
            user("u3", json!([text("b"), picture(), text("c")])),
            None,
        ),
        entry("t1", says("m1", ""), None),
        entry(
            "t1",
            json!({"type": "plan", "id": "p1", "text": "# Plan"}),
            None,
        ),
    ]));
    let user = |text: &str, mid_turn| Item::User {
        text: text.to_string(),
        sent: true,
        mid_turn,
        pictures: Vec::new(),
        mail: None,
        notes: Vec::new(),
    };
    assert_eq!(
        items,
        [
            user("a", false),
            user("b\nc", true),
            Item::Assistant {
                text: "# Plan".to_string(),
                message_id: Some("p1".to_string()),
            },
        ]
    );
}

/// A fake `codex` in a temporary folder, started and greeted.
struct Fake {
    _dir: TempDir,
    cli: PathBuf,
    codex: ShortLived,
}

impl Fake {
    /// `replies` and `exits` as in [`CliScript`].
    async fn start(replies: Vec<(&str, String)>, exits: Vec<(String, i32)>) -> Fake {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let init =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/codex/initialize.json");
        let init = serde_json::from_str(&std::fs::read_to_string(init).unwrap()).unwrap();
        let mut rules = vec![("\"initialize\"".to_string(), vec![reply(&init)])];
        rules.extend(
            replies
                .into_iter()
                .map(|(on, out)| (on.to_string(), vec![out])),
        );
        let script = CliScript {
            replies: rules,
            exits,
            ..CliScript::default()
        };
        let cli = write_recording_cli(&bin, Codex.executable(), &script).unwrap();
        let env = AgentEnv {
            home: dir.path().to_path_buf(),
            search_path: Some(bin.into_os_string()),
        };
        let ctx = AgentCtx {
            env: &env,
            dir: None,
        };
        let codex = ShortLived::start(ctx).await.unwrap();
        Fake {
            _dir: dir,
            cli,
            codex,
        }
    }

    async fn read(&mut self, thread: &Value) -> Result<Vec<Item>, DriverError> {
        read(self.codex.client(), thread, cwd()).await
    }

    /// The params of each `thread/items/list` it read.
    fn asked(&self) -> Vec<Value> {
        read_recording(&self.cli)
            .unwrap()
            .stdin
            .iter()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|message| message["method"] == "thread/items/list")
            .map(|message| message["params"].clone())
            .collect()
    }
}

/// A response line to the request read, without `jsonrpc` as Codex writes it.
fn reply(result: &Value) -> String {
    format!(r#"{{"id":{{{{id}}}},"result":{result}}}"#)
}

const LIST: &str = "\"thread/items/list\"";
const SECOND_PAGE: &str = "\"cursor\":\"c2\"";

fn thread() -> Value {
    json!({"id": ID, "historyMode": "paginated", "preview": "p"})
}

/// The first of two pages.
fn first_page() -> String {
    reply(&json!({
        "data": [
            entry("t1", user("u1", json!([text("go")])), Some(10)),
            entry("t1", says("m2", "second"), Some(30)),
        ],
        "nextCursor": "c2",
    }))
}

#[tokio::test]
async fn history_reads_every_page() {
    let second = result_of(vec![
        entry("t1", says("m1", "first"), Some(20)),
        entry("t1", says("m3", "third"), Some(40)),
    ]);
    let mut fake = Fake::start(
        vec![(SECOND_PAGE, reply(&second)), (LIST, first_page())],
        vec![],
    )
    .await;
    assert_eq!(
        briefs(&fake.read(&thread()).await.unwrap()),
        [
            "user: go",
            "assistant: first",
            "assistant: second",
            "assistant: third",
        ]
    );
    assert_eq!(
        fake.asked(),
        [
            json!({"threadId": ID, "limit": 100}),
            json!({"threadId": ID, "limit": 100, "cursor": "c2"}),
        ]
    );
}

#[tokio::test]
async fn history_needs_the_new_format() {
    let mut fake = Fake::start(vec![(LIST, first_page())], vec![]).await;
    for mode in [Some("legacy"), None, Some("other")] {
        let mut thread = thread();
        match mode {
            Some(mode) => thread["historyMode"] = json!(mode),
            None => drop(thread.as_object_mut().unwrap().remove("historyMode")),
        }
        assert_eq!(
            fake.read(&thread).await,
            Err(DriverError::HistoryMissing),
            "{mode:?}"
        );
    }
    assert_eq!(fake.asked(), Vec::<Value>::new());
}

#[tokio::test]
async fn history_fails_as_a_whole() {
    let refused = r#"{"id":{{id}},"error":{"code":-32600,"message":"no such cursor"}}"#.to_string();
    let mut fake = Fake::start(vec![(SECOND_PAGE, refused), (LIST, first_page())], vec![]).await;
    assert_eq!(
        fake.read(&thread()).await,
        Err(DriverError::Rejected("no such cursor".to_string()))
    );
    assert_eq!(fake.asked().len(), 2);

    let mut fake = Fake::start(
        // An empty line for the second page: the process ends without an answer.
        vec![(SECOND_PAGE, String::new()), (LIST, first_page())],
        vec![(SECOND_PAGE.to_string(), 3)],
    )
    .await;
    let failed = fake.read(&thread()).await;
    assert!(matches!(failed, Err(DriverError::Spawn(_))), "{failed:?}");
}

#[tokio::test]
async fn history_unexpected_replies() {
    let item = says("m1", "x");
    for result in [
        json!({"nextCursor": null}),
        json!({"data": [{"turnId": "t1"}], "nextCursor": null}),
        json!({"data": [{"item": item}], "nextCursor": null}),
        json!({"data": [{"turnId": "t1", "item": {"id": "m1"}}], "nextCursor": null}),
        json!({"data": [], "nextCursor": 2}),
    ] {
        let parsed = page(result.clone());
        assert!(
            matches!(parsed, Err(DriverError::Protocol(_))),
            "{result}: {parsed:?}"
        );
    }

    // Every page says `c2` comes next.
    let mut fake = Fake::start(vec![(LIST, first_page())], vec![]).await;
    let stuck = fake.read(&thread()).await;
    assert!(matches!(stuck, Err(DriverError::Protocol(_))), "{stuck:?}");
    assert_eq!(fake.asked().len(), 2);
    let nameless = fake.read(&json!({"historyMode": "paginated"})).await;
    assert!(
        matches!(nameless, Err(DriverError::Protocol(_))),
        "{nameless:?}"
    );
}

#[tokio::test]
async fn history_empty() {
    let mut fake = Fake::start(vec![(LIST, reply(&result_of(vec![])))], vec![]).await;
    assert_eq!(fake.read(&thread()).await, Err(DriverError::HistoryMissing));
    for thread in [
        json!({"id": ID, "historyMode": "paginated", "preview": ""}),
        json!({"id": ID, "historyMode": "paginated"}),
    ] {
        assert_eq!(fake.read(&thread).await, Ok(vec![]), "{thread}");
    }
}

#[test]
fn history_shows_the_pictures_the_text_names() {
    let (one, two) = (picture_line("01"), picture_line("02"));
    let entries = vec![
        entry(
            "t1",
            user(
                "u1",
                json!([picture(), picture(), text(&format!("look\n\n{one}\n{two}"))]),
            ),
            Some(1),
        ),
        entry("t1", user("u2", json!([picture(), text(&two)])), Some(2)),
        entry("t2", user("u3", json!([picture(), text(&one)])), Some(3)),
    ];
    assert_eq!(
        briefs_of(result_of(entries)),
        ["user: look +01 +02", "user mid-turn:  +02", "user:  +01"]
    );
}

#[test]
fn history_shows_mail() {
    // PRD-57 R1 and R2 (Codex 0.180.0, 2026-12-26), de-identified.
    let items = content_of(fixture("mail.json"));
    let users = user_items(&items);
    assert_eq!(users[0], (IDLE_MAIL.1, false, Some(IDLE_MAIL.0)));
    assert!(users[1].0.starts_with("Run this one shell command"));
    assert_eq!(
        users[2..],
        [
            (BUSY_MAIL.1, true, Some(BUSY_MAIL.0)),
            (AFTER_BUSY_MAIL, true, None)
        ]
    );
}

#[test]
fn history_shows_what_a_team_sends_as_live() {
    // In the shape of `mail.json`.
    for (prompt, item) in team_prompts() {
        let entries = vec![
            entry("t1", user("u1", json!([text(&prompt)])), Some(1)),
            entry("t1", user("u2", json!([text("typed")])), Some(2)),
            entry("t1", user("u3", json!([text(&prompt)])), Some(3)),
        ];
        let items = content_of(result_of(entries));
        assert_eq!(items[0], item);
        assert_eq!(items.len(), 3);
        assert_eq!(items[2], read_mid_turn(item));
    }
}
