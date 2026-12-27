//! What the tests of several adapters share.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::session::{Item, Mail, MailFrom, Picture, PluginSwitches, Prompt, with_pictures};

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
    let text = text.to_string();
    Mail { from, text }.to_prompt()
}
