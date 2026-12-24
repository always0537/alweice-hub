//! agy's plugins against a fake `agy` that copies them into its home folder, its output taken
//! from agy 1.6.4.

use hub_platform::testing::{Change, StateRule};
use serde_json::json;

use super::*;
use crate::adapters::plugins::testing::{
    HUB_ID, MARKET, Rig, assert_same_folder, check_limits, fixture, runs,
};
use crate::plugins::MARKER_FILE;

const LIST: &str = "plugin list --json";
const INSTALL: &str = "plugin install <store>/plugins/demo";
const ENABLE: &str = "plugin enable demo";
const UNINSTALL: &str = "plugin uninstall demo";

fn sample(name: &str) -> String {
    fixture(&format!("agy/plugins/{name}"))
}

/// Where agy keeps the plugin `name`.
fn installed(rig: &Rig, name: &str) -> PathBuf {
    let home = &rig.ctx().env.home;
    home.join(".gemini/config/plugins").join(name)
}

/// A plugin folder packed by the Hub `hub`, or by nobody the Hub knows.
fn write_plugin(folder: &Path, hub: Option<&str>, content: &str) {
    std::fs::create_dir_all(folder).unwrap();
    std::fs::write(folder.join("SKILL.md"), content).unwrap();
    if let Some(hub) = hub {
        let marker = Marker {
            plugin: "demo".into(),
            marketplace: "01JMARKET".into(),
            marketplace_name: "qa".into(),
            commit: "0a1b2c3".into(),
            packed_at: "2026-12-24T16:18:28Z".into(),
            hub: hub.into(),
        };
        let text = serde_json::to_string(&marker).unwrap();
        std::fs::write(folder.join(MARKER_FILE), text).unwrap();
    }
}

fn content(rig: &Rig) -> String {
    std::fs::read_to_string(installed(rig, "demo").join("SKILL.md")).unwrap()
}

/// What agy lists for `demo`.
fn demo(rig: &Rig, enabled: bool) -> Value {
    let mut all: Value = serde_json::from_str(&sample("list.json")).unwrap();
    let mut demo = all[0].take();
    demo["enabled"] = json!(enabled);
    demo["path"] = json!(installed(rig, "demo"));
    demo
}

fn list(plugins: &[Value]) -> StateRule {
    StateRule {
        stdout: format!("{:#}\n", json!(plugins)),
        ..StateRule::args(&["plugin", "list", "--json"])
    }
}

fn install(rig: &Rig) -> StateRule {
    let folder = rig.store.join("plugins").join("demo");
    StateRule::args(&["plugin", "install", folder.to_str().unwrap()])
}

/// An `agy` whose `demo` is on when the state `on` is there. With the state `was_off`, one
/// installed starts off. The store holds `demo` with the content `new`. `first` goes before
/// its own rules.
fn agy(rig: &Rig, first: Vec<StateRule>) -> PathBuf {
    write_plugin(&rig.store.join("plugins/demo"), Some(HUB_ID), "new");
    let folder = installed(rig, "demo");
    let on = rig.state("on");
    let turn_on = Change::Write(on.clone(), String::new());
    let copy = Change::Copy {
        from: rig.store.join("plugins/demo"),
        to: folder.clone(),
    };
    let mut rules = first;
    rules.extend([
        StateRule {
            missing: vec![folder.clone()],
            stdout: "[]\n".into(),
            ..StateRule::args(&["plugin", "list", "--json"])
        },
        StateRule {
            exists: vec![on.clone()],
            ..list(&[demo(rig, true)])
        },
        list(&[demo(rig, false)]),
        StateRule {
            exists: vec![rig.state("was_off")],
            changes: vec![copy.clone()],
            stdout: sample("install.txt"),
            ..install(rig)
        },
        StateRule {
            changes: vec![copy, turn_on.clone()],
            stdout: sample("install.txt"),
            ..install(rig)
        },
        StateRule {
            exists: vec![folder.clone()],
            changes: vec![turn_on],
            stdout: "Enabled plugin \"demo\"\n".into(),
            ..StateRule::args(&["plugin", "enable", "demo"])
        },
        StateRule {
            exists: vec![folder.clone()],
            changes: vec![Change::Remove(folder), Change::Remove(on)],
            ..StateRule::args(&["plugin", "uninstall", "demo"])
        },
        StateRule {
            stderr: sample("uninstall_missing.txt"),
            exit_code: 1,
            ..StateRule::args(&["plugin", "uninstall", "demo"])
        },
    ]);
    rig.cli(&rules)
}

/// The commands since `before`, with `/` in the store's path.
fn commands(rig: &Rig, cli: &Path, before: usize) -> Vec<String> {
    let commands = rig.commands(cli, before);
    commands.iter().map(|c| c.replace('\\', "/")).collect()
}

#[test]
fn usable_servers() {
    let usable = |servers: &[Value]| {
        let named = servers.iter().enumerate();
        let mcp = named.map(|(i, s)| (i.to_string(), s.clone())).collect();
        Agy.plugins().usable(&mcp)
    };
    let rooted = json!({"command": "npx", "args": ["${CLAUDE_PLUGIN_ROOT}/x"]});
    assert!(usable(&[]));
    assert!(usable(&[
        rooted.clone(),
        json!({"url": "https://x.example"})
    ]));
    assert!(!usable(&[rooted, json!({"command": "node"})]));
    assert!(!usable(&[json!({"command": "npx", "args": ["${TOKEN}"]})]));
    for bad in [
        json!({"type": "ws", "url": "wss://x.example"}),
        json!({"type": "streamable-http", "url": "https://x.example"}),
        json!({"type": "http", "url": "https://x.example", "headersHelper": "make"}),
    ] {
        assert!(!usable(std::slice::from_ref(&bad)), "{bad}");
    }
}

#[tokio::test]
async fn lists_what_is_installed() {
    let rig = Rig::new(&Agy);
    let raw = StateRule {
        stdout: sample("list.json"),
        ..StateRule::args(&["plugin", "list", "--json"])
    };
    rig.cli(&[raw]);
    let found = |name: &str, enabled, ours: bool| Found {
        name: name.into(),
        marketplace: ours.then(|| MARKET.into()),
        version: Some("1.0.0".into()),
        enabled,
        ours,
        error: None,
    };
    assert_eq!(rig.list().await.unwrap(), [found("demo", true, false)]);

    let plugin = |name: &str, hub, enabled| {
        write_plugin(&installed(&rig, name), hub, "");
        let mut plugin = demo(&rig, enabled);
        plugin["name"] = json!(name);
        plugin["path"] = json!(installed(&rig, name));
        plugin
    };
    let mut bare = plugin("bare", None, true);
    bare.as_object_mut().unwrap().remove("version");
    rig.cli(&[list(&[
        plugin("demo", Some(HUB_ID), true),
        plugin("off", Some(HUB_ID), false),
        plugin("neighbour", Some("01JANOTHERHUB"), true),
        bare,
    ])]);
    assert_eq!(
        rig.list().await.unwrap(),
        [
            found("demo", true, true),
            found("off", false, true),
            found("neighbour", true, false),
            Found {
                version: None,
                ..found("bare", true, false)
            },
        ]
    );
}

#[tokio::test]
async fn a_list_that_fails() {
    let rig = Rig::new(&Agy);
    let fails = |stdout: &str, stderr: &str, exit_code| {
        rig.cli(&[StateRule {
            stdout: stdout.into(),
            stderr: stderr.into(),
            exit_code,
            ..StateRule::args(&["plugin", "list", "--json"])
        }]);
    };
    fails("Hello me@x.example\n", "", 0);
    assert_eq!(
        rig.list().await.unwrap_err().message,
        "agy plugin list did not print a list: Hello [email]"
    );
    fails("[]", "no settings of me@x.example\n", 1);
    assert_eq!(
        rig.list().await.unwrap_err().message,
        "no settings of [email]"
    );
}

#[tokio::test]
async fn it_gives_up_at_the_limits() {
    check_limits(&Agy, true).await;
}

#[tokio::test]
async fn turn_on_installs() {
    for reinstall in [false, true] {
        let rig = Rig::new(&Agy);
        let cli = agy(&rig, vec![]);
        rig.turn_on(reinstall).await.unwrap();
        assert_eq!(commands(&rig, &cli, 0), [LIST, INSTALL, ENABLE, LIST]);
        assert_eq!(rig.demo().await, Some(true));
    }
}

#[tokio::test]
async fn turn_on_enables() {
    let rig = Rig::new(&Agy);
    rig.set_state(&["was_off"]);
    write_plugin(&installed(&rig, "demo"), Some(HUB_ID), "old");
    let cli = agy(&rig, vec![]);
    rig.turn_on(false).await.unwrap();
    assert_eq!(commands(&rig, &cli, 0), [LIST, INSTALL, ENABLE, LIST]);
    assert_eq!(rig.demo().await, Some(true));
}

#[tokio::test]
async fn turn_on_twice() {
    let rig = Rig::new(&Agy);
    rig.set_state(&["on"]);
    write_plugin(&installed(&rig, "demo"), Some(HUB_ID), "old");
    let cli = agy(&rig, vec![]);
    rig.turn_on(false).await.unwrap();
    assert_eq!(commands(&rig, &cli, 0), [LIST]);
    assert_eq!(content(&rig), "old");
}

#[tokio::test]
async fn an_earlier_off_is_turned_on() {
    let rig = Rig::new(&Agy);
    rig.set_state(&["was_off"]);
    agy(&rig, vec![]);
    rig.turn_on(false).await.unwrap();
    assert_eq!(rig.demo().await, Some(true));
}

#[tokio::test]
async fn reinstall_takes_the_new_content() {
    for (state, after) in [
        (&["on"][..], &[LIST, INSTALL, LIST][..]),
        (&["was_off"], &[LIST, INSTALL, LIST, ENABLE, LIST]),
    ] {
        let rig = Rig::new(&Agy);
        rig.set_state(state);
        write_plugin(&installed(&rig, "demo"), Some(HUB_ID), "old");
        let cli = agy(&rig, vec![]);
        rig.turn_on(true).await.unwrap();
        assert_eq!(commands(&rig, &cli, 0), after);
        assert_eq!(rig.demo().await, Some(true));
        assert_eq!(content(&rig), "new");
    }
}

#[tokio::test]
async fn turn_off_ends_off() {
    let rig = Rig::new(&Agy);
    rig.set_state(&["on"]);
    write_plugin(&installed(&rig, "demo"), Some(HUB_ID), "old");
    let cli = agy(&rig, vec![]);
    rig.turn_off().await.unwrap();
    assert_eq!(commands(&rig, &cli, 0), [LIST, UNINSTALL, LIST]);
    assert_eq!(rig.demo().await, None);

    let before = runs(&cli).len();
    rig.turn_off().await.unwrap();
    assert_eq!(commands(&rig, &cli, before), [LIST]);

    // Turned off in agy itself.
    write_plugin(&installed(&rig, "demo"), Some(HUB_ID), "old");
    let before = runs(&cli).len();
    rig.turn_off().await.unwrap();
    assert_eq!(commands(&rig, &cli, before), [LIST]);
}

#[tokio::test]
async fn remove_ends_gone() {
    let rig = Rig::new(&Agy);
    write_plugin(&installed(&rig, "demo"), Some(HUB_ID), "old");
    let cli = agy(&rig, vec![]);
    rig.remove().await.unwrap();
    assert_eq!(commands(&rig, &cli, 0), [LIST, UNINSTALL, LIST]);
    assert_eq!(rig.demo().await, None);

    let before = runs(&cli).len();
    rig.remove().await.unwrap();
    assert_eq!(commands(&rig, &cli, before), [LIST]);
}

#[tokio::test]
async fn another_source_is_left_alone() {
    let rig = Rig::new(&Agy);
    rig.set_state(&["on"]);
    write_plugin(&installed(&rig, "demo"), None, "theirs");
    let cli = agy(&rig, vec![]);
    let refused = Err(PluginError {
        message: "a plugin named demo from another source is already installed".into(),
    });
    assert_eq!(rig.turn_on(false).await, refused);
    assert_eq!(rig.turn_on(true).await, refused);
    assert_eq!(rig.turn_off().await, refused);
    assert_eq!(rig.remove().await, refused);
    assert_eq!(commands(&rig, &cli, 0), [LIST; 4]);
    assert_eq!(content(&rig), "theirs");
}

/// `args` ends with `exit_code`, prints `stderr`, and changes nothing.
fn broken(rule: StateRule, exit_code: i32, stderr: &str) -> StateRule {
    StateRule {
        stderr: stderr.into(),
        exit_code,
        ..rule
    }
}

fn all_broken(rig: &Rig, exit_code: i32, stderr: &str) -> Vec<StateRule> {
    let enable = StateRule::args(&["plugin", "enable", "demo"]);
    let uninstall = StateRule::args(&["plugin", "uninstall", "demo"]);
    [install(rig), enable, uninstall]
        .map(|rule| broken(rule, exit_code, stderr))
        .to_vec()
}

#[tokio::test]
async fn a_change_that_fails() {
    let rig = Rig::new(&Agy);
    let failing = all_broken(&rig, 1, "Error: not for me@x.example\n");
    agy(&rig, failing);
    let said = Err(PluginError {
        message: "Error: not for [email]".into(),
    });
    assert_eq!(rig.turn_on(false).await, said);
    rig.set_state(&["on"]);
    write_plugin(&installed(&rig, "demo"), Some(HUB_ID), "old");
    // It is on, but not known to be the new content.
    assert_eq!(rig.turn_on(true).await, said);
    assert_eq!(rig.turn_off().await, said);
    assert_eq!(rig.remove().await, said);
}

#[tokio::test]
async fn success_is_checked() {
    let rig = Rig::new(&Agy);
    agy(&rig, all_broken(&rig, 0, ""));
    let message = |result: Result<(), PluginError>| result.unwrap_err().message;
    assert_eq!(
        message(rig.turn_on(false).await),
        "agy plugin enable had no effect"
    );
    rig.set_state(&["on"]);
    write_plugin(&installed(&rig, "demo"), Some(HUB_ID), "old");
    for result in [rig.turn_off().await, rig.remove().await] {
        assert_eq!(message(result), "agy plugin uninstall had no effect");
    }
}

#[tokio::test]
async fn runs_in_the_work_folder() {
    let rig = Rig::new(&Agy);
    let cli = agy(&rig, vec![]);
    assert!(!rig.work.exists());
    rig.turn_on(false).await.unwrap();
    rig.remove().await.unwrap();
    let runs = runs(&cli);
    assert_eq!(runs.len(), 7);
    for run in runs {
        assert_same_folder(&run.cwd, &rig.work);
        let update = run.env.get("AGY_CLI_DISABLE_AUTO_UPDATE");
        assert_eq!(update.map(String::as_str), Some("true"));
    }
}

#[tokio::test]
async fn without_the_cli() {
    let rig = Rig::new(&Agy);
    let hint = Err(PluginError {
        message: "agy not found on PATH. Install it, then refresh.".into(),
    });
    assert_eq!(rig.turn_on(true).await, hint);
    assert_eq!(rig.list().await.map(|_| ()), hint);
}
