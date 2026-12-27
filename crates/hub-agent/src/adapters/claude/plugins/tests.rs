//! Claude Code's plugins against a fake `claude` that keeps what is installed in files, its
//! output taken from Claude Code 2.1.356.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use hub_agent_base::adapters::plugins::testing::{
    DEMO, MARKET, ProjectRig, Rig, assert_same_folder, check_limits, runs,
};
use hub_platform::testing::{Change, StateRule};
use serde_json::{Value, json};

use super::*;

const LIST: &str = "plugin list --json";
const ADD_STORE: &str = "plugin marketplace add <store> --json";
const INSTALL: &str = "plugin install demo@alweice-hub-a1b2c3 --scope user --json";
const ENABLE: &str = "plugin enable demo@alweice-hub-a1b2c3 --scope user --json";
const DISABLE: &str = "plugin disable demo@alweice-hub-a1b2c3 --scope user --json";
const UNINSTALL: &str = "plugin uninstall demo@alweice-hub-a1b2c3 --scope user --json";

fn fixture(name: &str) -> String {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    hub_agent_base::adapters::plugins::testing::fixture(&folder, name)
}

fn sample(name: &str) -> String {
    fixture(&format!("claude/plugins/{name}.json"))
}

/// The Hub's `demo` as Claude lists it.
fn demo(enabled: bool) -> Value {
    let mut all: Value = serde_json::from_str(&sample("list")).unwrap();
    let mut demo = all[0].take();
    demo["enabled"] = json!(enabled);
    demo
}

fn change(verb: &str) -> StateRule {
    StateRule::args(&["plugin", verb, DEMO, "--scope", "user", "--json"])
}

/// A `claude` with the Hub's `demo` installed when the state `installed` is there, and on when
/// `on` is. `others` are listed too. `first` goes before its own rules.
fn claude(rig: &Rig, others: &[Value], first: Vec<StateRule>) -> PathBuf {
    let (installed, on) = (rig.state("installed"), rig.state("on"));
    let list = |ours: Option<Value>| {
        let all: Vec<Value> = ours.into_iter().chain(others.iter().cloned()).collect();
        StateRule {
            stdout: format!("{:#}\n", Value::Array(all)),
            ..StateRule::args(&["plugin", "list", "--json"])
        }
    };
    let store = rig.store.to_str().unwrap();
    let write = |path: &PathBuf| Change::Write(path.clone(), String::new());
    let mut rules = first;
    rules.extend([
        StateRule {
            missing: vec![installed.clone()],
            ..list(None)
        },
        StateRule {
            exists: vec![on.clone()],
            ..list(Some(demo(true)))
        },
        list(Some(demo(false))),
        StateRule {
            stdout: sample("marketplace_add"),
            ..StateRule::args(&["plugin", "marketplace", "add", store, "--json"])
        },
        StateRule {
            changes: vec![write(&installed), write(&on)],
            stdout: sample("install"),
            ..change("install")
        },
        StateRule {
            exists: vec![on.clone()],
            stdout: sample("enable_again"),
            exit_code: 1,
            ..change("enable")
        },
        StateRule {
            exists: vec![installed.clone()],
            changes: vec![write(&on)],
            ..change("enable")
        },
        StateRule {
            exists: vec![on.clone()],
            changes: vec![Change::Remove(on.clone())],
            ..change("disable")
        },
        StateRule {
            exists: vec![installed.clone()],
            changes: vec![Change::Remove(on), Change::Remove(installed)],
            ..change("uninstall")
        },
        StateRule {
            stdout: sample("uninstall_missing"),
            exit_code: 1,
            ..change("uninstall")
        },
    ]);
    rig.cli(&rules)
}

/// Someone else's plugin called `demo`.
fn other_demo() -> Value {
    json!({"id": "demo@team", "version": "3.0.0", "scope": "user", "enabled": true})
}

#[test]
fn usable_servers() {
    let mcp = BTreeMap::from([
        (
            "a".to_string(),
            json!({"command": "node", "args": ["${CLAUDE_PLUGIN_ROOT}/x"]}),
        ),
        (
            "b".to_string(),
            json!({"type": "sse", "url": "https://x.example"}),
        ),
        (
            "c".to_string(),
            json!({"type": "ws", "url": "wss://x.example"}),
        ),
        (
            "d".to_string(),
            json!({"type": "streamable-http", "url": "https://x.example"}),
        ),
        (
            "e".to_string(),
            json!({"url": "https://x.example", "headersHelper": "make"}),
        ),
    ]);
    assert!(Claude.plugins().usable(&mcp));
    assert!(Claude.plugins().usable(&BTreeMap::new()));
}

#[tokio::test]
async fn lists_what_is_installed() {
    let rig = Rig::new(&Claude);
    let list = |text: String| {
        rig.cli(&[StateRule {
            stdout: text,
            ..StateRule::args(&["plugin", "list", "--json"])
        }]);
    };
    let ours = Found {
        name: "demo".into(),
        marketplace: Some(MARKET.into()),
        version: Some("1.0.0".into()),
        enabled: true,
        ours: true,
        from_other_hub: false,
        packed: None,
        error: None,
    };
    list(sample("list"));
    assert_eq!(rig.list().await.unwrap(), std::slice::from_ref(&ours));

    // The store has a newer one, and it is off.
    let mut newer = demo(false);
    newer["folderVersion"] = json!("2.0.0");
    let all = json!([
        newer,
        {"id": "a@b@team", "version": "3.0.0", "scope": "user", "enabled": true},
        {"id": "bare@team", "scope": "user", "enabled": false},
        {"id": "demo@project", "version": "1", "scope": "project", "enabled": true},
        {"id": "x@builtin", "version": "unknown", "scope": "user", "enabled": true},
    ]);
    list(format!("{all:#}"));
    let team = |name: &str, version: Option<&str>, enabled| Found {
        name: name.into(),
        marketplace: Some("team".into()),
        version: version.map(str::to_string),
        enabled,
        ours: false,
        from_other_hub: false,
        packed: None,
        error: None,
    };
    assert_eq!(
        rig.list().await.unwrap(),
        [
            Found {
                version: Some("2.0.0".into()),
                enabled: false,
                ..ours
            },
            team("a@b", Some("3.0.0"), true),
            team("bare", None, false),
        ]
    );
}

#[tokio::test]
async fn knows_another_hubs_plugins() {
    let rig = Rig::new(&Claude);
    let all = [MARKET, "alweice-hub-ffffff", "team"]
        .map(|market| json!({"id": format!("demo@{market}"), "scope": "user", "enabled": true}));
    rig.cli(&[StateRule {
        stdout: json!(all).to_string(),
        ..StateRule::args(&["plugin", "list", "--json"])
    }]);
    let found = rig.list().await.unwrap();
    let flags: Vec<_> = found.iter().map(|p| (p.ours, p.from_other_hub)).collect();
    assert_eq!(flags, [(true, false), (false, true), (false, false)]);
}

#[tokio::test]
async fn a_plugin_with_errors_is_listed() {
    let rig = Rig::new(&Claude);
    rig.cli(&[StateRule {
        stdout: sample("list_errors"),
        ..StateRule::args(&["plugin", "list", "--json"])
    }]);
    let found = rig.list().await.unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].ours && found[0].enabled);
    assert_eq!(found[0].version.as_deref(), Some("1.0.0"));
    assert_eq!(
        found[0].error.as_deref(),
        Some("Marketplace alweice-hub-a1b2c3 failed to load: cache-miss")
    );
}

#[tokio::test]
async fn a_list_that_fails() {
    let rig = Rig::new(&Claude);
    let list = |stdout: &str, stderr: &str, exit_code| {
        rig.cli(&[StateRule {
            stdout: stdout.into(),
            stderr: stderr.into(),
            exit_code,
            ..StateRule::args(&["plugin", "list", "--json"])
        }]);
    };
    list("Hello me@x.example\n", "", 0);
    assert_eq!(
        rig.list().await.unwrap_err().message,
        "claude plugin list did not print a list: Hello [email]"
    );
    list("[]", "WARNING: old\nno settings of me@x.example\n", 1);
    assert_eq!(
        rig.list().await.unwrap_err().message,
        "no settings of [email]"
    );
}

#[tokio::test]
async fn it_gives_up_at_the_limits() {
    check_limits(&Claude, true, |_| ()).await;
}

#[tokio::test]
async fn turn_on_installs() {
    for reinstall in [false, true] {
        let rig = Rig::new(&Claude);
        let cli = claude(&rig, &[], vec![]);
        rig.turn_on(reinstall).await.unwrap();
        let direct = if reinstall { &[][..] } else { &[ENABLE, LIST] };
        let whole = [direct, &[ADD_STORE, LIST, INSTALL, LIST]].concat();
        assert_eq!(rig.commands(&cli, 0), whole);
        assert_eq!(rig.demo().await, Some(true));
    }
}

#[tokio::test]
async fn turn_on_makes_the_store_known_when_it_has_to() {
    let rig = Rig::new(&Claude);
    rig.set_state(&["installed"]);
    let known = rig.state("known");
    let store = rig.store.to_str().unwrap();
    let first = vec![
        StateRule {
            missing: vec![known.clone()],
            stdout: r#"{"outcome":"failed","message":"unknown marketplace"}"#.into(),
            exit_code: 1,
            ..change("enable")
        },
        StateRule {
            changes: vec![Change::Write(known, String::new())],
            ..StateRule::args(&["plugin", "marketplace", "add", store, "--json"])
        },
    ];
    let cli = claude(&rig, &[], first);
    rig.turn_on(false).await.unwrap();
    assert_eq!(
        rig.commands(&cli, 0),
        [ENABLE, LIST, ADD_STORE, LIST, ENABLE, LIST]
    );
    assert_eq!(rig.demo().await, Some(true));
}

#[tokio::test]
async fn turn_on_finds_a_store_that_moved() {
    let rig = Rig::new(&Claude);
    rig.set_state(&["installed", "on"]);
    let known = rig.state("known");
    let store = rig.store.to_str().unwrap();
    let first = vec![
        StateRule {
            missing: vec![known.clone()],
            stdout: sample("list_errors"),
            ..StateRule::args(&["plugin", "list", "--json"])
        },
        StateRule {
            changes: vec![Change::Write(known, String::new())],
            ..StateRule::args(&["plugin", "marketplace", "add", store, "--json"])
        },
    ];
    let cli = claude(&rig, &[], first);
    rig.turn_on(false).await.unwrap();
    assert_eq!(rig.commands(&cli, 0), [ENABLE, LIST, ADD_STORE, LIST]);
    assert_eq!(rig.found().await.unwrap().error, None);
}

#[tokio::test]
async fn turn_on_enables() {
    let rig = Rig::new(&Claude);
    rig.set_state(&["installed"]);
    let cli = claude(&rig, &[], vec![]);
    rig.turn_on(false).await.unwrap();
    assert_eq!(rig.commands(&cli, 0), [ENABLE, LIST]);
    assert_eq!(rig.demo().await, Some(true));
}

#[tokio::test]
async fn turn_on_twice() {
    let rig = Rig::new(&Claude);
    rig.set_state(&["installed", "on"]);
    let cli = claude(&rig, &[], vec![]);
    rig.turn_on(false).await.unwrap();
    assert_eq!(rig.commands(&cli, 0), [ENABLE, LIST]);
}

#[tokio::test]
async fn reinstall_takes_the_new_content() {
    for state in [&["installed", "on"][..], &["installed"]] {
        let rig = Rig::new(&Claude);
        rig.set_state(state);
        let cli = claude(&rig, &[], vec![]);
        rig.turn_on(true).await.unwrap();
        assert_eq!(rig.commands(&cli, 0), [ADD_STORE, LIST, INSTALL, LIST]);
        assert_eq!(rig.demo().await, Some(true));
    }
}

#[tokio::test]
async fn a_reinstall_that_leaves_it_off_enables_it() {
    let rig = Rig::new(&Claude);
    rig.set_state(&["installed"]);
    let cli = claude(&rig, &[], vec![change("install")]);
    rig.turn_on(true).await.unwrap();
    assert_eq!(
        rig.commands(&cli, 0),
        [ADD_STORE, LIST, INSTALL, LIST, ENABLE, LIST]
    );
    assert_eq!(rig.demo().await, Some(true));
}

#[tokio::test]
async fn turn_off_ends_off() {
    let rig = Rig::new(&Claude);
    rig.set_state(&["installed", "on"]);
    let cli = claude(&rig, &[], vec![]);
    rig.turn_off().await.unwrap();
    assert_eq!(rig.commands(&cli, 0), [DISABLE, LIST]);
    assert_eq!(rig.demo().await, Some(false));

    for state in [&["installed"][..], &[]] {
        rig.set_state(state);
        let before = runs(&cli).len();
        rig.turn_off().await.unwrap();
        assert_eq!(rig.commands(&cli, before), [DISABLE, LIST]);
    }
}

#[tokio::test]
async fn remove_ends_gone() {
    let rig = Rig::new(&Claude);
    rig.set_state(&["installed", "on"]);
    let cli = claude(&rig, &[], vec![]);
    rig.remove().await.unwrap();
    assert_eq!(rig.commands(&cli, 0), [LIST, UNINSTALL, LIST]);
    assert_eq!(rig.demo().await, None);

    let before = runs(&cli).len();
    rig.remove().await.unwrap();
    assert_eq!(rig.commands(&cli, before), [LIST]);
}

#[tokio::test]
async fn another_source_is_left_alone() {
    let rig = Rig::new(&Claude);
    let cli = claude(&rig, &[other_demo()], vec![]);
    let refused = "a plugin named demo from another source (team) is already installed";
    for (reinstall, commands) in [
        // Claude Code notes `demo` of the Hub as on, although it is not installed: that is undone.
        (false, &[ENABLE, LIST, ADD_STORE, LIST, DISABLE][..]),
        (true, &[ADD_STORE, LIST]),
    ] {
        let before = runs(&cli).len();
        assert_eq!(rig.turn_on(reinstall).await.unwrap_err().message, refused);
        assert_eq!(rig.commands(&cli, before), commands);
    }
    let before = runs(&cli).len();
    assert_eq!(rig.turn_off().await.unwrap_err().message, refused);
    rig.remove().await.unwrap();
    assert_eq!(rig.commands(&cli, before), [DISABLE, LIST, LIST]);

    // Both are installed: only the Hub's id is ever named.
    let theirs = rig.others().await;
    rig.set_state(&["installed"]);
    let before = runs(&cli).len();
    rig.turn_on(false).await.unwrap();
    assert_eq!(rig.commands(&cli, before), [ENABLE, LIST]);
    assert_eq!(rig.demo().await, Some(true));
    assert_eq!(rig.others().await, theirs);
    let before = runs(&cli).len();
    rig.turn_off().await.unwrap();
    rig.remove().await.unwrap();
    assert_eq!(
        rig.commands(&cli, before),
        [DISABLE, LIST, LIST, UNINSTALL, LIST]
    );
}

#[tokio::test]
async fn another_source_with_other_capitals_is_the_same_name() {
    let rig = Rig::new(&Claude);
    let mut other = other_demo();
    other["id"] = json!("Demo@team");
    claude(&rig, &[other], vec![]);
    let refused = "a plugin named Demo from another source (team) is already installed";
    assert_eq!(rig.turn_on(false).await.unwrap_err().message, refused);
    assert_eq!(rig.turn_off().await.unwrap_err().message, refused);
    assert_eq!(rig.demo().await, None);
}

/// `verb` ends with `exit_code`, prints `stdout`, and changes nothing.
fn broken(verb: &str, exit_code: i32, stdout: &str) -> StateRule {
    StateRule {
        stdout: stdout.into(),
        exit_code,
        ..change(verb)
    }
}

#[tokio::test]
async fn a_change_that_fails() {
    let rig = Rig::new(&Claude);
    let no = r#"{"outcome":"failed","message":"not for me@x.example"}"#;
    let verbs = ["install", "enable", "disable", "uninstall"];
    claude(&rig, &[], verbs.map(|verb| broken(verb, 1, no)).to_vec());
    let said = Err(PluginError {
        message: "not for [email]".into(),
    });
    assert_eq!(rig.turn_on(false).await, said);
    rig.set_state(&["installed"]);
    assert_eq!(rig.turn_on(false).await, said);
    rig.set_state(&["installed", "on"]);
    // It is on, but not known to be the new content.
    assert_eq!(rig.turn_on(true).await, said);
    assert_eq!(rig.turn_off().await, said);
    assert_eq!(rig.remove().await, said);

    let store = rig.store.to_str().unwrap();
    let add = StateRule {
        stderr: "no such folder\n".into(),
        exit_code: 1,
        ..StateRule::args(&["plugin", "marketplace", "add", store, "--json"])
    };
    rig.set_state(&[]);
    let cli = claude(&rig, &[], vec![add]);
    let before = runs(&cli).len();
    assert_eq!(
        rig.turn_on(false).await.unwrap_err().message,
        "no such folder"
    );
    assert_eq!(
        rig.commands(&cli, before),
        [ENABLE, LIST, ADD_STORE, DISABLE]
    );
}

#[tokio::test]
async fn success_is_checked() {
    let rig = Rig::new(&Claude);
    let first = vec![
        broken("install", 0, r#"{"outcome":"ok","message":"Installed"}"#),
        broken("enable", 0, ""),
        broken("disable", 0, ""),
        broken("uninstall", 0, ""),
    ];
    claude(&rig, &[], first);
    let message = |result: Result<(), PluginError>| result.unwrap_err().message;
    assert_eq!(
        message(rig.turn_on(false).await),
        "claude plugin install had no effect: Installed"
    );
    rig.set_state(&["installed"]);
    assert_eq!(
        message(rig.turn_on(false).await),
        "claude plugin enable had no effect"
    );
    rig.set_state(&["installed", "on"]);
    assert_eq!(
        message(rig.turn_off().await),
        "claude plugin disable had no effect"
    );
    assert_eq!(
        message(rig.remove().await),
        "claude plugin uninstall had no effect"
    );
}

#[tokio::test]
async fn install_copy_takes_the_stores_content() {
    // Not installed, then installed.
    let rig = Rig::new(&Claude);
    let cli = claude(&rig, &[], vec![]);
    for _ in 0..2 {
        let before = runs(&cli).len();
        rig.install_copy().await.unwrap();
        assert_eq!(rig.commands(&cli, before), [ADD_STORE, INSTALL, LIST]);
        assert!(rig.found().await.is_some());
    }

    // Next to the user's own.
    rig.set_state(&[]);
    claude(&rig, &[other_demo()], vec![]);
    let theirs = rig.others().await;
    assert_eq!(theirs.len(), 1);
    rig.install_copy().await.unwrap();
    assert!(rig.found().await.is_some());
    assert_eq!(rig.others().await, theirs);
}

#[tokio::test]
async fn install_copy_that_fails() {
    let rig = Rig::new(&Claude);
    for (exit_code, said) in [
        (1, "not for [email]"),
        (0, "claude plugin install had no effect: not for [email]"),
    ] {
        let first = broken(
            "install",
            exit_code,
            r#"{"message":"not for me@x.example"}"#,
        );
        claude(&rig, &[other_demo()], vec![first]);
        assert_eq!(rig.install_copy().await.unwrap_err().message, said);
    }
}

#[tokio::test]
async fn set_on_leaves_it_so() {
    let rig = Rig::new(&Claude);
    let cli = claude(&rig, &[other_demo()], vec![]);
    let theirs = rig.others().await;
    for (state, on, commands) in [
        (&["installed"][..], true, &[LIST, ENABLE, LIST][..]),
        (&["installed", "on"], false, &[LIST, DISABLE, LIST]),
        (&["installed", "on"], true, &[LIST]),
        (&["installed"], false, &[LIST]),
        (&[], false, &[LIST]),
    ] {
        rig.set_state(state);
        let before = runs(&cli).len();
        rig.set_on(on).await.unwrap();
        assert_eq!(rig.commands(&cli, before), commands);
        assert_eq!(rig.demo().await, (!state.is_empty()).then_some(on));
        assert_eq!(rig.others().await, theirs);
    }
    rig.set_state(&[]);
    let before = runs(&cli).len();
    assert_eq!(
        rig.set_on(true).await.unwrap_err().message,
        "the Hub's plugin demo is not installed"
    );
    assert_eq!(rig.commands(&cli, before), [LIST]);

    for (exit_code, stdout, off, on) in [
        (1, r#"{"message":"no"}"#, "no", "no"),
        (
            0,
            "",
            "claude plugin disable had no effect",
            "claude plugin enable had no effect",
        ),
    ] {
        let first = ["enable", "disable"].map(|verb| broken(verb, exit_code, stdout));
        claude(&rig, &[], first.to_vec());
        rig.set_state(&["installed", "on"]);
        assert_eq!(rig.set_on(false).await.unwrap_err().message, off);
        rig.set_state(&["installed"]);
        assert_eq!(rig.set_on(true).await.unwrap_err().message, on);
    }
}

const REMOVE_OWN: &str = "plugin uninstall demo@team --scope user --keep-data --json";

fn remove_own() -> StateRule {
    StateRule::args(&REMOVE_OWN.split(' ').collect::<Vec<_>>())
}

#[tokio::test]
async fn remove_own_leaves_the_rest() {
    let rig = Rig::new(&Claude);
    rig.set_state(&["own"]);
    let own = rig.state("own");
    // The same plugin in a project stays when the user's is removed.
    let mut in_a_project = other_demo();
    in_a_project["scope"] = json!("project");
    let elsewhere = json!({"id": "demo@elsewhere", "scope": "user", "enabled": false});
    let list = |all: &[Value]| StateRule {
        stdout: json!(all).to_string(),
        ..StateRule::args(&["plugin", "list", "--json"])
    };
    let rest = [demo(false), in_a_project, elsewhere];
    let mut all = rest.to_vec();
    all.push(other_demo());
    let cli = rig.cli(&[
        StateRule {
            exists: vec![own.clone()],
            ..list(&all)
        },
        list(&rest),
        StateRule {
            changes: vec![Change::Remove(own)],
            ..remove_own()
        },
    ]);
    let mut left = rig.list().await.unwrap();
    assert_eq!(left.len(), 3);
    left.pop();

    let before = runs(&cli).len();
    rig.remove_own().await.unwrap();
    assert_eq!(rig.commands(&cli, before), [LIST, REMOVE_OWN, LIST]);
    assert_eq!(rig.list().await.unwrap(), left);

    let before = runs(&cli).len();
    rig.remove_own().await.unwrap();
    assert_eq!(rig.commands(&cli, before), [LIST]);
}

#[tokio::test]
async fn remove_own_that_fails() {
    let rig = Rig::new(&Claude);
    for (exit_code, said) in [
        (1, "not for [email]"),
        (0, "claude plugin uninstall had no effect: not for [email]"),
    ] {
        let rule = StateRule {
            stdout: r#"{"message":"not for me@x.example"}"#.into(),
            exit_code,
            ..remove_own()
        };
        claude(&rig, &[other_demo()], vec![rule]);
        assert_eq!(rig.remove_own().await.unwrap_err().message, said);
    }
}

#[test]
fn saved_data() {
    let mut rig = Rig::new(&Claude);
    let has = |rig: &Rig| {
        let driver = Claude.plugins();
        driver.has_saved_data(rig.ctx(), "my.plug_in", "odd.mk_1")
    };
    let folder = |account: &Path| account.join("plugins/data/my-plug_in-odd-mk_1");
    let default = Claude.default_dir(&rig.ctx().env.home);
    assert!(!has(&rig));
    std::fs::create_dir_all(folder(&default)).unwrap();
    assert!(!has(&rig));
    std::fs::write(folder(&default).join("notes.json"), "{}").unwrap();
    assert!(has(&rig));

    let account = rig.dir.path().join("work-account");
    rig.account = Some(account.clone());
    assert!(!has(&rig));
    std::fs::create_dir_all(folder(&account).join("folder")).unwrap();
    assert!(has(&rig));
}

#[test]
fn stamps() {
    let mut rig = Rig::new(&Claude);
    let default = Claude.default_dir(&rig.ctx().env.home);
    let account = rig.dir.path().join("work-account");
    for (dir, chosen) in [(default, None), (account.clone(), Some(account))] {
        rig.account = chosen;
        let stamp = || Claude.plugins().stamp(rig.ctx()).unwrap();
        for file in [
            "settings.json",
            "plugins/installed_plugins.json",
            "plugins/known_marketplaces.json",
        ] {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let without = stamp();
            assert_eq!(stamp(), without);
            std::fs::write(&path, "{}").unwrap();
            let with = stamp();
            assert_ne!(with, without, "{file}");
            assert_eq!(stamp(), with);
            std::fs::write(&path, r#"{"a":1}"#).unwrap();
            assert_ne!(stamp(), with, "{file}");
            // The same length, at another time.
            let changed = stamp();
            let later = std::time::SystemTime::now() + std::time::Duration::from_secs(9);
            let written = std::fs::File::options().write(true).open(&path).unwrap();
            written.set_modified(later).unwrap();
            assert_ne!(stamp(), changed, "{file}");
            std::fs::remove_file(&path).unwrap();
            assert_eq!(stamp(), without, "{file}");
        }
    }
}

#[tokio::test]
async fn backups_are_refused() {
    let rig = Rig::new(&Claude);
    let cli = claude(&rig, &[other_demo()], vec![]);
    assert!(rig.back_up().await.is_err());
    assert!(rig.put_back().await.is_err());
    assert!(runs(&cli).is_empty());
    assert!(!rig.backup().exists());
}

#[tokio::test]
async fn runs_in_the_work_folder() {
    let mut rig = Rig::new(&Claude);
    let cli = claude(&rig, &[], vec![]);
    assert!(!rig.work.exists());
    rig.list().await.unwrap();
    let account = rig.dir.path().join("work-account");
    rig.account = Some(account.clone());
    rig.turn_on(false).await.unwrap();
    for (i, run) in runs(&cli).iter().enumerate() {
        assert_same_folder(&run.cwd, &rig.work);
        assert!(!run.env.contains_key("CLAUDECODE"));
        let dir = run.env.get("CLAUDE_CONFIG_DIR").map(PathBuf::from);
        assert_eq!(dir, (i > 0).then(|| account.clone()));
    }

    // One from the environment the Hub was started in goes.
    let env = |dir: Option<&Path>| {
        let mut cmd = Command::new("x");
        CLAUDE_PLUGINS.0.set_env(&mut cmd, dir);
        let envs = cmd.as_std().get_envs();
        envs.map(|(k, v)| (k.to_owned(), v.map(OsStr::to_owned)))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        env(None),
        [
            ("CLAUDECODE".into(), None),
            ("CLAUDE_CONFIG_DIR".into(), None)
        ]
    );
    assert_eq!(
        env(Some(&account)),
        [
            ("CLAUDECODE".into(), None),
            ("CLAUDE_CONFIG_DIR".into(), Some(account.clone().into()))
        ]
    );
}

#[tokio::test]
async fn without_the_cli() {
    let rig = Rig::new(&Claude);
    let hint = Err(PluginError {
        message: "claude not found on PATH. Install it, then refresh.".into(),
    });
    assert_eq!(rig.turn_on(true).await, hint);
    assert_eq!(rig.list().await.map(|_| ()), hint);
}

const SETTINGS: &str = ".claude/settings.local.json";

#[test]
fn writes_a_project() {
    let project = ProjectRig::new(&Claude);
    let none = Written::default();
    assert_eq!(project.write(&[], &none, &[]), none);

    let ours = project.write(&[("jira", true), ("wiki", false)], &none, &[SETTINGS]);
    let text = "{\n  \"enabledPlugins\": {\n    \"jira@alweice-hub-a1b2c3\": true,\n    \"wiki@alweice-hub-a1b2c3\": false\n  }\n}\n";
    assert_eq!(project.text(SETTINGS).unwrap(), text);
    assert_eq!(project.names_in(".claude"), ["settings.local.json"]);
    let expected = Written {
        plugins: ["jira", "wiki"].map(String::from).into(),
        files: [(SETTINGS.to_string(), true)].into(),
        folders: [".claude".to_string()].into(),
        ..Written::default()
    };
    assert_eq!(ours, expected);

    // A file of the user's, with plugins of others in it.
    let own = "{\r\n  \"model\": \"opus\",\r\n  \"enabledPlugins\": {\r\n    \"jira@team\": false,\r\n    \"jira@alweice-hub-ffffff\": true\r\n  },\r\n  \"env\": {}\r\n}";
    project.put(SETTINGS, own);
    let theirs = project.write(&[("jira", true)], &none, &[SETTINGS]);
    let with = own.replace(
        "ffffff\": true",
        "ffffff\": true,\r\n    \"jira@alweice-hub-a1b2c3\": true",
    );
    assert_eq!(project.text(SETTINGS).unwrap(), with);
    assert_eq!(theirs.files, [(SETTINGS.to_string(), false)].into());
    assert!(theirs.folders.is_empty());
    let off = project.write(&[("jira", false)], &theirs, &[SETTINGS]);
    let with_off = with.replace("a1b2c3\": true", "a1b2c3\": false");
    assert_eq!(project.text(SETTINGS).unwrap(), with_off);
    assert_eq!(project.write(&[], &off, &[SETTINGS]), none);
    assert_eq!(project.text(SETTINGS).unwrap(), own);
}

#[test]
fn leaves_nothing_behind() {
    let project = ProjectRig::new(&Claude);
    let none = Written::default();
    let ours = project.write(&[("jira", true)], &none, &[SETTINGS]);
    assert_eq!(project.write(&[], &ours, &[SETTINGS]), none);
    assert!(project.names_in("").is_empty());

    // The folder was there, or someone put something in it.
    project.put(".claude/settings.json", "{}");
    let ours = project.write(&[("jira", true)], &none, &[SETTINGS]);
    assert_eq!(project.write(&[], &ours, &[SETTINGS]), none);
    assert_eq!(project.names_in(".claude"), ["settings.json"]);
    let with_folder = Written {
        folders: [".claude".to_string()].into(),
        ..project.write(&[("jira", true)], &none, &[SETTINGS])
    };
    assert_eq!(project.write(&[], &with_folder, &[SETTINGS]), none);
    assert_eq!(project.names_in(".claude"), ["settings.json"]);

    // Nobody wrote down that the Hub's are there.
    let ours = project.write(&[("jira", true)], &none, &[SETTINGS]);
    assert_eq!(ours.files.len(), 1);
    assert_eq!(project.write(&[], &none, &[SETTINGS]), none);
    assert_eq!(project.names_in(".claude"), ["settings.json"]);
}

#[test]
fn one_that_makes_no_sense() {
    let project = ProjectRig::new(&Claude);
    let before = Written {
        plugins: ["old".to_string()].into(),
        ..Written::default()
    };
    for text in ["{ // mine\n}", "[]", "{\"enabledPlugins\": 1}"] {
        project.put(SETTINGS, text);
        for switches in [&[("jira", true)][..], &[]] {
            let not_written = NotWritten {
                problem: ProjectProblem::Unreadable,
                written: Box::new(before.clone()),
            };
            let plan = project.plan(switches, &before);
            assert_eq!(plan, Err(ProjectProblem::Unreadable));
            assert_eq!(project.try_write(switches, &before), Err(not_written));
            assert_eq!(project.text(SETTINGS).unwrap(), text);
        }
    }
}

#[test]
fn a_tracked_file_is_left_alone() {
    let mut project = ProjectRig::new(&Claude);
    let none = Written::default();
    project.put(SETTINGS, "{}");
    project.tracked.insert(SETTINGS.to_string());
    let not_written = project.try_write(&[("jira", true)], &none).unwrap_err();
    assert_eq!(not_written.problem, ProjectProblem::Tracked);
    assert_eq!(*not_written.written, none);
    assert_eq!(project.text(SETTINGS).unwrap(), "{}");
}

const TEAM_SETTINGS: &str = ".claude/settings.json";

/// A plugin as Claude lists it for the project at `root`.
fn in_project(id: &str, scope: &str, root: &Path) -> Value {
    // What it says of `enabled` is never right here.
    json!({"id": id, "version": "1.0.0", "scope": scope, "enabled": true, "projectPath": root})
}

fn lists(all: &[Value]) -> StateRule {
    StateRule {
        stdout: json!(all).to_string(),
        ..StateRule::args(&["plugin", "list", "--json"])
    }
}

/// `name files enabled` of each of the project's plugins.
async fn copies(project: &ProjectRig) -> Vec<String> {
    let copies = project.list().await.unwrap().into_iter();
    let text = |copy: hub_agent_base::plugins::ProjectCopy| {
        let files = copy.files.join(" ");
        format!("{} {files} {}", copy.found.name, copy.found.enabled)
    };
    copies.map(text).collect()
}

#[tokio::test]
async fn lists_what_a_project_has() {
    let project = ProjectRig::new(&Claude);
    let root = &project.root;
    let other = project.rig.dir.path().join("other");
    let mut newer = in_project("local@team", "local", root);
    newer["folderVersion"] = json!("2.0.0");
    let shouted = PathBuf::from(root.to_str().unwrap().to_uppercase());
    let no_path = json!({"id": "none@team", "scope": "local", "enabled": true});
    project.rig.cli(&[lists(&[
        json!({"id": "mine@team", "scope": "user", "enabled": true}),
        in_project("both@team", "project", root),
        in_project("team@team", "project", root),
        newer,
        in_project("both@team", "local", root),
        in_project("away@team", "local", &other),
        in_project(DEMO, "local", root),
        in_project("theirs@alweice-hub-ffffff", "local", root),
        in_project("x@builtin", "local", root),
        in_project("managed@team", "managed", root),
        in_project("shouted@team", "local", &shouted),
        no_path,
    ])]);
    // The local file goes before the team's.
    let local = json!({"enabledPlugins": {"local@team": true, "both@team": false, DEMO: true}});
    project.put(SETTINGS, &local.to_string());
    let team = json!({"enabledPlugins": {"team@team": true, "both@team": true}});
    project.put(TEAM_SETTINGS, &team.to_string());

    let found = |name: &str, market: &str, version: &str, enabled| Found {
        name: name.into(),
        marketplace: Some(market.into()),
        version: Some(version.into()),
        enabled,
        ours: false,
        from_other_hub: market.starts_with("alweice-hub-"),
        packed: None,
        error: None,
    };
    let copy = |found: Found, files: &[&str]| hub_agent_base::plugins::ProjectCopy {
        found,
        files: files.iter().map(|file| file.to_string()).collect(),
    };
    let mut expected = vec![
        copy(found("local", "team", "2.0.0", true), &[SETTINGS]),
        copy(
            found("both", "team", "1.0.0", false),
            &[SETTINGS, TEAM_SETTINGS],
        ),
        copy(
            found("theirs", "alweice-hub-ffffff", "1.0.0", false),
            &[SETTINGS],
        ),
        copy(found("team", "team", "1.0.0", true), &[TEAM_SETTINGS]),
    ];
    if dir_key(&shouted) == dir_key(root) {
        let shouted = copy(found("shouted", "team", "1.0.0", false), &[SETTINGS]);
        expected.insert(3, shouted);
    }
    assert_eq!(project.list().await.unwrap(), expected);
    // The user's are what they were.
    let names = project.rig.list().await.unwrap().into_iter();
    let names: Vec<String> = names.map(|found| found.name).collect();
    assert_eq!(names, ["mine"]);

    project
        .rig
        .cli(&[lists(&[in_project("a@team", "local", root)])]);
    let on = r#"{"enabledPlugins": {"a@team": true}}"#;
    // A file that makes no sense says nothing.
    for (local, team, is_on) in [
        ("{}", on, true),
        ("{ // mine\n}", on, true),
        (r#"{"enabledPlugins": {"a@team": "yes"}}"#, on, true),
        ("{}", "[]", false),
    ] {
        project.put(SETTINGS, local);
        project.put(TEAM_SETTINGS, team);
        let shown = copies(&project).await;
        assert_eq!(shown, [format!("a {SETTINGS} {is_on}")], "{local} {team}");
    }
    // Nor does one that is reached through a link.
    let away = project.rig.dir.path().join("away");
    std::fs::rename(root.join(".claude"), &away).unwrap();
    std::fs::write(away.join("settings.json"), on).unwrap();
    assert_eq!(copies(&project).await, [format!("a {SETTINGS} false")]);
    hub_agent_base::adapters::testing::link(&away, &root.join(".claude"));
    assert_eq!(copies(&project).await, [format!("a {SETTINGS} false")]);
}

#[tokio::test]
async fn removes_a_projects_copy() {
    let project = ProjectRig::new(&Claude);
    let (rig, root) = (&project.rig, &project.root);
    let [local, team] = ["local", "team"].map(|name| rig.state(name));
    let uninstall = |scope: &str| {
        let args = ["plugin", "uninstall", "demo@team", "--scope", scope];
        StateRule::args(&[&args[..], &["--keep-data", "--json"]].concat())
    };
    let gone = |scope: &str, state: &PathBuf| StateRule {
        changes: vec![Change::Remove(state.clone())],
        ..uninstall(scope)
    };
    // What stays whatever is removed.
    let rest = [
        json!({"id": "demo@team", "scope": "user", "enabled": true}),
        in_project("demo@elsewhere", "local", root),
    ];
    let with = |scopes: &[&str]| {
        let own = scopes.iter();
        let own = own.map(|scope| in_project("demo@team", scope, root));
        lists(&own.chain(rest.iter().cloned()).collect::<Vec<Value>>())
    };
    let states = |rules: Vec<StateRule>| {
        let mut all = rules;
        all.extend([
            StateRule {
                exists: vec![local.clone(), team.clone()],
                ..with(&["local", "project"])
            },
            StateRule {
                exists: vec![local.clone()],
                ..with(&["local"])
            },
            StateRule {
                exists: vec![team.clone()],
                ..with(&["project"])
            },
            with(&[]),
            gone("local", &local),
            gone("project", &team),
        ]);
        rig.cli(&all)
    };
    const LOCAL: &str = "plugin uninstall demo@team --scope local --keep-data --json";
    const TEAM: &str = "plugin uninstall demo@team --scope project --keep-data --json";
    let cli = states(Vec::new());
    for (there, commands) in [
        (&["local"][..], &[LIST, LOCAL, LIST][..]),
        (&["team"], &[LIST, TEAM, LIST]),
        (&["local", "team"], &[LIST, LOCAL, TEAM, LIST]),
        (&[], &[LIST]),
    ] {
        rig.set_state(there);
        let before = runs(&cli).len();
        project.remove_copy().await.unwrap();
        assert_eq!(rig.commands(&cli, before), commands);
        for run in &runs(&cli)[before..] {
            let is_change = run.args[1] == "uninstall";
            assert_same_folder(&run.cwd, if is_change { root } else { &rig.work });
        }
    }

    // What the CLI says of how it went does not count: only whether it is still there.
    rig.set_state(&["local"]);
    let says_no = r#"{"outcome":"failed","message":"it is in use"}"#;
    states(vec![StateRule {
        stdout: says_no.into(),
        exit_code: 1,
        ..uninstall("local")
    }]);
    let failed = project.remove_copy().await.unwrap_err();
    assert_eq!(failed.message, "it is in use");
    states(vec![uninstall("local")]);
    let failed = project.remove_copy().await.unwrap_err();
    assert_eq!(failed.message, "claude plugin uninstall had no effect");
    states(vec![StateRule {
        stdout: says_no.into(),
        exit_code: 1,
        ..gone("local", &local)
    }]);
    project.remove_copy().await.unwrap();
}
