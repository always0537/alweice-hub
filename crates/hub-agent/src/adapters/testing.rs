//! What the tests of several adapters share.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::session::{Picture, PluginSwitches, Prompt, with_pictures};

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
