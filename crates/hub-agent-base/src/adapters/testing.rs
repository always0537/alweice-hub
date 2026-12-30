//! What the tests of several adapters share.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::session::{
    Folder, Item, Mail, MailFrom, MailKind, Picture, PluginSwitches, Prompt, Report, ReportState,
    SessionEvent, ToolKind, with_notes, with_pictures,
};

/// Waits for every pid to be gone. The fakes sleep for 60 seconds or wait for stdin, so one
/// gone within 10 was ended.
pub async fn assert_gone(pids: &[u32]) {
    let platform = hub_platform::native();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let alive: Vec<_> = pids.iter().filter(|&&p| platform.is_alive(p)).collect();
        if alive.is_empty() {
            return;
        }
        assert!(Instant::now() < deadline, "still alive: {alive:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The switches of a project with `jenkins` on and `jira` off.
pub fn plugin_switches(folders: &Path) -> PluginSwitches {
    PluginSwitches {
        market: "alweice-hub-1a2b".into(),
        hub: "01JHUB".into(),
        folders: folders.to_path_buf(),
        switches: [("jenkins".to_string(), true), ("jira".to_string(), false)].into(),
    }
}

/// Gives the project `dir` plugin settings of its own for every kind of agent.
pub fn write_project_settings(dir: &Path) {
    for (file, content) in [
        (
            ".claude/settings.json",
            r#"{"enabledPlugins":{"own@team":true}}"#,
        ),
        (
            ".codex/config.toml",
            "[plugins.\"own@team\"]\nenabled = true\n",
        ),
        (".agents/plugins.json", r#"{"exclude":["own"]}"#),
    ] {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
}

/// A link at `at` to `target`. Where this Windows user may not make one, a folder gets a junction,
/// which needs no right; for a file it is `false`, and says so.
pub fn link(target: &Path, at: &Path) -> bool {
    use std::io::ErrorKind::Unsupported;
    match hub_platform::make_link(target.to_str().unwrap(), at) {
        Ok(()) => true,
        Err(e) if e.kind() == Unsupported && target.is_dir() => {
            let mut make = std::process::Command::new("cmd");
            make.args(["/d", "/c", "mklink", "/J"]);
            let paths = [at, target].map(|path| path.to_str().unwrap().replace('/', "\\"));
            let made = make.args(paths).output().unwrap();
            assert!(made.status.success(), "{made:?}");
            true
        }
        Err(e) if e.kind() == Unsupported => {
            eprintln!("skipped: cannot make links here: {e}");
            false
        }
        Err(e) => panic!("{e}"),
    }
}

/// Every file and folder under `dir`; a file with its content.
pub fn tree(dir: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut all = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            all.extend(tree(&path));
            all.insert(path, None);
        } else {
            let content = std::fs::read(&path).unwrap();
            all.insert(path, Some(content));
        }
    }
    all
}

/// The line of the picture whose id is `n` (two hex digits) 32 times.
pub fn picture_line(n: &str) -> String {
    with_pictures("", &[picture_path(n)])
}

fn picture_path(n: &str) -> PathBuf {
    PathBuf::from(format!("/data/attachments/{}", picture_id(n)))
}

pub fn picture_id(n: &str) -> String {
    format!("{}.png", n.repeat(32))
}

/// `typed` with the pictures `01` (a PNG, content `AAAA`) and `02` (a JPEG, content `BBBB`).
pub fn with_two_pictures(typed: &str) -> Prompt {
    let picture = |media_type, base64: &str| Picture {
        media_type,
        base64: base64.into(),
    };
    Prompt {
        text: with_pictures(typed, &[picture_path("01"), picture_path("02")]),
        pictures: vec![picture("image/png", "AAAA"), picture("image/jpeg", "BBBB")],
    }
}

/// Of each user item: its text, whether it was read in a turn, and the title of the session that
/// sent it.
pub fn user_items(items: &[Item]) -> Vec<(&str, bool, Option<&str>)> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::User {
                text,
                mid_turn,
                mail,
                ..
            } => {
                if let Some(mail) = mail {
                    assert_eq!(mail.text, *text);
                    assert_eq!(mail.from.session, "01MB0000000000000000000000");
                    assert_eq!(mail.from.agent, "Codex");
                    assert_eq!(mail.from.machine, "OFFICE-PC");
                }
                let from = mail.as_ref().map(|mail| mail.from.title.as_str());
                Some((text.as_str(), *mid_turn, from))
            }
            _ => None,
        })
        .collect()
}

/// The recorded mail to an idle agent: its sender's title and its text.
pub const IDLE_MAIL: (&str, &str) = (
    "修 \"登入\"\n第二行",
    "測試跑完了嗎？\n\n  第二段 \"引號\" <b>x</b>\n- a\n- b\n(No tools are needed: just reply OK.)",
);
/// The recorded mail to a busy agent, and what the user sent right after it.
pub const BUSY_MAIL: (&str, &str) = ("修登入", "忙碌時的信\n\n第二段，請在回答裡寫 APPLE。");
pub const AFTER_BUSY_MAIL: &str = "Also include the word BANANA.\nThis is the user's second line.";

/// A mail as an agent is given it.
pub fn mail_prompt(text: &str) -> String {
    let from = MailFrom {
        session: "01MB0000000000000000000000".to_string(),
        title: "修登入".to_string(),
        agent: "Codex".to_string(),
        machine: "OFFICE-PC".to_string(),
    };
    Mail::new(from, text).to_prompt()
}

/// What the Hub gives an agent in a team, with the item a live session shows for it: a message
/// of every kind, and messages with the mails kept for them before them.
pub fn team_prompts() -> Vec<(String, Item)> {
    let peer = |title: &str| MailFrom {
        session: "01MB0000000000000000000000".to_string(),
        title: title.to_string(),
        agent: "Codex".to_string(),
        machine: "OFFICE-PC".to_string(),
    };
    // The worker writes the line that stands before the user's message.
    let text = "All pass\n\n[Alweice Hub] The message:\n改用 B 方案";
    let plain = Mail::new(peer("修登入"), text);
    let lead = Mail {
        kind: Some(MailKind::Lead),
        ..plain.clone()
    };
    let task = Mail {
        kind: Some(MailKind::Task),
        lead: Some(peer("Release")),
        ..plain.clone()
    };
    let report = Mail {
        kind: Some(MailKind::Report),
        report: Some(Report {
            state: ReportState::Done,
            reason: None,
            background: 1,
            user_said: vec!["Skip the slow ones".to_string()],
        }),
        ..plain.clone()
    };
    let notes = vec![report.clone(), plain.clone(), lead.clone()];

    let shown = |typed: &str, mail: Option<&Mail>, notes: Vec<Mail>| {
        let message = mail.map_or(typed.to_string(), Mail::to_prompt);
        let prompt = with_notes(&notes, &message);
        let mut folder = Folder::new();
        folder.push_prompt(typed, Vec::new(), mail.cloned(), notes, true, false);
        (prompt, folder.items().remove(0))
    };
    let mut prompts: Vec<_> = [&lead, &task, &report]
        .map(|mail| shown(text, Some(mail), Vec::new()))
        .into();
    prompts.push(shown("How is\nit going?", None, notes.clone()));
    prompts.push(shown("look\n\n[File: /w/a.log]", None, notes.clone()));
    prompts.push(shown(text, Some(&plain), notes));
    prompts
}

/// `item`, a user item, as one the agent read while a turn ran.
pub fn read_mid_turn(mut item: Item) -> Item {
    if let Item::User { mid_turn, .. } = &mut item {
        *mid_turn = true;
    }
    item
}

/// A call to each of the Hub's tools for teams: the tool and its arguments.
pub fn team_calls() -> [(&'static str, Value); 6] {
    let worker = "01MB0000000000000000000000";
    [
        ("list_agents", json!({})),
        (
            "create_worker",
            json!({"agent": "Work", "title": "Fix tests", "task": "Run them\nall"}),
        ),
        ("stop_worker", json!({"worker": worker})),
        ("end_worker", json!({"worker": worker})),
        (
            "answer_worker",
            json!({"worker": worker, "request": "g1-q1", "option": "allow"}),
        ),
        (
            "ask_user",
            json!({"worker": worker, "request": "g1-q1", "note": "要裝這個嗎？"}),
        ),
    ]
}

/// The server and tool of calls that look like the Hub's own to a tool for teams and are not.
pub const NOT_TEAM_CALLS: [(&str, &str); 3] = [
    ("other", "ask_user"),
    ("alweice-hub", "list_sessions"),
    ("alweice-hub", "send_message"),
];

/// The card of [`team_calls`]: how an agent's `events` for one call must look.
pub fn assert_team_card(events: &[SessionEvent], tool: &str, arguments: &Value) {
    let [call, result] = events else {
        panic!("{events:?}");
    };
    let SessionEvent::ToolCall {
        title,
        kind: Some(ToolKind::Team),
        target: Some(target),
        input: Some(input),
        diff: None,
        todos: None,
        picture: None,
        truncated: false,
        ..
    } = call
    else {
        panic!("{call:?}");
    };
    assert_eq!((title.as_str(), target.as_str()), (tool, tool));
    assert_eq!(serde_json::from_str::<Value>(input).unwrap(), *arguments);

    let mut before = Folder::new();
    before.push_event(call);
    let mut after = before.clone();
    after.push_event(result);
    let mut want = before.items().remove(0);
    let ended = after.items().remove(0);
    if let (
        Item::Tool { ok, output, .. },
        Item::Tool {
            ok: ended_ok,
            output: ended_output,
            ..
        },
    ) = (&mut want, &ended)
    {
        assert_eq!(*ended_ok, Some(true));
        (*ok, *output) = (*ended_ok, ended_output.clone());
    }
    assert_eq!(ended, want, "only the result is new");
}
