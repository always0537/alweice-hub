//! agy's plugins against a fake `agy` that copies them into its home folder, its output taken
//! from agy 1.6.4.

use hub_agent_base::adapters::plugins::testing::{
    HUB_ID, MARKET, ProjectRig, Rig, assert_same_folder, check_limits, runs,
};
use hub_agent_base::adapters::testing::{link, tree};
use hub_agent_base::plugins::MARKER_FILE;
use hub_platform::testing::{Change, StateRule};
use serde_json::json;

use super::*;

const LIST: &str = "plugin list --json";
const INSTALL: &str = "plugin install <store>/plugins/demo";
const ENABLE: &str = "plugin enable demo";
const UNINSTALL: &str = "plugin uninstall demo";

fn fixture(name: &str) -> String {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    hub_agent_base::adapters::plugins::testing::fixture(&folder, name)
}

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
            content: None,
        };
        let text = serde_json::to_string(&marker).unwrap();
        std::fs::write(folder.join(MARKER_FILE), text).unwrap();
    }
}

/// Installs the Hub's `demo` from an earlier packing than the one in the store.
fn write_old(rig: &Rig) {
    let folder = installed(rig, "demo");
    write_plugin(&folder, Some(HUB_ID), "old");
    let file = folder.join(MARKER_FILE);
    let marker = std::fs::read_to_string(&file).unwrap();
    std::fs::write(file, marker.replace("0a1b2c3", "4d5e6f7")).unwrap();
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
        from_other_hub: false,
        packed: None,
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
    let marker = |name: &str| Marker::read(&installed(&rig, name));
    assert_eq!(marker("demo").unwrap().hub, HUB_ID);
    assert_eq!(marker("neighbour").unwrap().hub, "01JANOTHERHUB");
    assert_eq!(
        rig.list().await.unwrap(),
        [
            Found {
                packed: marker("demo"),
                ..found("demo", true, true)
            },
            Found {
                packed: marker("off"),
                ..found("off", false, true)
            },
            Found {
                from_other_hub: true,
                packed: marker("neighbour"),
                ..found("neighbour", true, false)
            },
            Found {
                version: None,
                ..found("bare", true, false)
            },
        ]
    );
}

#[tokio::test]
async fn knows_another_hubs_plugins() {
    for (hub, flags) in [
        (Some(HUB_ID), (true, false)),
        (Some("01JANOTHERHUB"), (false, true)),
        (None, (false, false)),
    ] {
        let rig = Rig::new(&Agy);
        write_plugin(&installed(&rig, "demo"), hub, "");
        rig.cli(&[list(&[demo(&rig, true)])]);
        let found = rig.list().await.unwrap();
        assert_eq!((found[0].ours, found[0].from_other_hub), flags, "{hub:?}");
    }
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
    check_limits(&Agy, true, |_| ()).await;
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
async fn install_copy_takes_the_stores_content() {
    type Before = fn(&Rig);
    let theirs: Before = |rig| write_plugin(&installed(rig, "demo"), None, "theirs");
    for (state, before, on) in [
        (&[][..], (|_| ()) as Before, true),
        (&["on"], write_old, true),
        // Turned off in agy itself: it stays off.
        (&["was_off"], write_old, false),
        (&["on"], theirs, true),
    ] {
        let rig = Rig::new(&Agy);
        rig.set_state(state);
        before(&rig);
        let cli = agy(&rig, vec![]);
        for _ in 0..2 {
            let before = runs(&cli).len();
            rig.install_copy().await.unwrap();
            assert_eq!(commands(&rig, &cli, before), [INSTALL, LIST]);
            let found = rig.found().await.unwrap();
            assert_eq!(found.packed, Some(rig.store_marker()));
            assert_eq!(found.enabled, on);
            assert_eq!(content(&rig), "new");
        }
    }
}

#[tokio::test]
async fn install_copy_that_fails() {
    let rig = Rig::new(&Agy);
    rig.set_state(&["on"]);
    write_old(&rig);
    for (exit_code, stderr, said) in [
        (1, "Error: not for me@x.example\n", "Error: not for [email]"),
        (0, "", "agy plugin install had no effect"),
    ] {
        agy(&rig, vec![broken(install(&rig), exit_code, stderr)]);
        assert_eq!(rig.install_copy().await.unwrap_err().message, said);
        assert_eq!(content(&rig), "old");
    }
}

#[tokio::test]
async fn set_on_leaves_it_so() {
    let rig = Rig::new(&Agy);
    let cli = agy(&rig, vec![]);
    // Off is gone, also for one the user turned off in agy itself.
    for state in [&["on"][..], &[]] {
        rig.set_state(state);
        write_old(&rig);
        let before = runs(&cli).len();
        rig.set_on(false).await.unwrap();
        assert_eq!(commands(&rig, &cli, before), [LIST, UNINSTALL, LIST]);
        assert_eq!(rig.found().await, None);
    }
    let before = runs(&cli).len();
    rig.set_on(false).await.unwrap();
    assert_eq!(
        rig.set_on(true).await.unwrap_err().message,
        "the Hub's plugin demo is not installed"
    );
    assert_eq!(commands(&rig, &cli, before), [LIST; 2]);

    write_old(&rig);
    let before = runs(&cli).len();
    rig.set_on(true).await.unwrap();
    rig.set_on(true).await.unwrap();
    assert_eq!(commands(&rig, &cli, before), [LIST, ENABLE, LIST, LIST]);
    assert_eq!(rig.demo().await, Some(true));
    assert_eq!(content(&rig), "old");

    for (exit_code, stderr, off, on) in [
        (1, "Error: no\n", "Error: no", "Error: no"),
        (
            0,
            "",
            "agy plugin uninstall had no effect",
            "agy plugin enable had no effect",
        ),
    ] {
        agy(&rig, all_broken(&rig, exit_code, stderr));
        rig.set_state(&["on"]);
        assert_eq!(rig.set_on(false).await.unwrap_err().message, off);
        rig.set_state(&[]);
        assert_eq!(rig.set_on(true).await.unwrap_err().message, on);
    }

    // The only one of its name is someone else's.
    write_plugin(&installed(&rig, "demo"), None, "theirs");
    std::fs::remove_file(installed(&rig, "demo").join(MARKER_FILE)).unwrap();
    let before = runs(&cli).len();
    for on in [true, false] {
        assert_eq!(
            rig.set_on(on).await.unwrap_err().message,
            "a plugin named demo from another source is already installed"
        );
    }
    assert_eq!(commands(&rig, &cli, before), [LIST; 2]);
}

/// Without a marketplace nothing says which one is meant, so it is no success either when
/// nothing is installed.
#[tokio::test]
async fn remove_own_is_refused() {
    let rig = Rig::new(&Agy);
    let cli = agy(&rig, vec![]);
    assert!(rig.remove_own().await.is_err());
    write_plugin(&installed(&rig, "demo"), None, "theirs");
    assert!(rig.remove_own().await.is_err());
    assert!(runs(&cli).is_empty());
    assert_eq!(content(&rig), "theirs");
}

/// Everything under `dir`, by its path from there.
fn tree_in(dir: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let all = tree(dir).into_iter();
    all.map(|(path, content)| (path.strip_prefix(dir).unwrap().to_path_buf(), content))
        .collect()
}

/// The names next to the backup, itself included.
fn beside_the_backup(rig: &Rig) -> Vec<String> {
    let Ok(all) = std::fs::read_dir(rig.backup().parent().unwrap()) else {
        return Vec::new();
    };
    all.map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

#[tokio::test]
async fn backs_up_a_plugin() {
    let rig = Rig::new(&Agy);
    let folder = installed(&rig, "demo");
    write_plugin(&folder, None, "theirs");
    write(&folder.join("skills/hello/run.sh"), "echo");
    std::fs::create_dir(folder.join("empty")).unwrap();
    let locked = folder.join("skills/locked.md");
    write(&locked, "locked");
    let writable = std::fs::metadata(&locked).unwrap().permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    std::fs::set_permissions(&locked, read_only).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let run = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(folder.join("skills/hello/run.sh"), run).unwrap();
    }
    let before = tree_in(&folder);

    rig.back_up().await.unwrap();
    assert_eq!(tree_in(&rig.backup()), before);
    assert_eq!(tree_in(&folder), before);
    assert_eq!(beside_the_backup(&rig), ["demo"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let copied = rig.backup().join("skills/hello/run.sh");
        let mode = std::fs::metadata(copied).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }

    // The first one stays, whatever became of the plugin.
    write_plugin(&folder, Some(HUB_ID), "new");
    rig.back_up().await.unwrap();
    assert_eq!(tree_in(&rig.backup()), before);
    assert_eq!(beside_the_backup(&rig), ["demo"]);

    std::fs::remove_dir_all(rig.backup()).unwrap();
    // Else the test's own folder could not be deleted on Windows.
    std::fs::set_permissions(&locked, writable).unwrap();
}

#[test]
fn the_version_in_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let version = || Agy.plugins().version_in(dir.path());
    assert_eq!(version(), None);
    for (text, expected) in [
        (r#"{"name":"demo","version":"1.2.0"}"#, Some("1.2.0")),
        (r#"{"name":"demo"}"#, None),
        (r#"{"version":2}"#, None),
        ("{", None),
    ] {
        write(&dir.path().join("plugin.json"), text);
        assert_eq!(version().as_deref(), expected, "{text}");
    }
}

#[tokio::test]
async fn a_plugin_that_cannot_be_backed_up() {
    let rig = Rig::new(&Agy);
    let folder = installed(&rig, "demo");
    rig.back_up().await.unwrap_err();
    assert_eq!(beside_the_backup(&rig), [""; 0]);

    #[cfg(unix)]
    {
        write_plugin(&folder, None, "theirs");
        let secret = rig.dir.path().join("secret");
        write(&secret.join("key"), "secret");
        for target in [secret.join("key"), secret] {
            let link = folder.join("link");
            std::os::unix::fs::symlink(target, &link).unwrap();
            let message = rig.back_up().await.unwrap_err().message;
            assert!(message.contains("it is a link"), "{message}");
            assert_eq!(beside_the_backup(&rig), [""; 0]);
            std::fs::remove_file(link).unwrap();
        }
        std::fs::remove_dir_all(rig.backup().parent().unwrap()).unwrap();
    }

    // Its folder cannot be made.
    write_plugin(&folder, None, "theirs");
    write(rig.backup().parent().unwrap(), "a file");
    rig.back_up().await.unwrap_err();
    assert!(!rig.backup().exists());
    assert_eq!(content(&rig), "theirs");
}

/// `agy plugin install <backup>`, which installs what is there.
fn install_backup(rig: &Rig) -> StateRule {
    StateRule {
        changes: vec![Change::Copy {
            from: rig.backup(),
            to: installed(rig, "demo"),
        }],
        stdout: sample("install.txt"),
        ..StateRule::args(&["plugin", "install", rig.backup().to_str().unwrap()])
    }
}

#[tokio::test]
async fn puts_a_plugin_back() {
    let rig = Rig::new(&Agy);
    let folder = installed(&rig, "demo");
    write_plugin(&folder, None, "theirs");
    write(&folder.join("skills/hello/SKILL.md"), "hello");
    let before = tree_in(&folder);
    rig.back_up().await.unwrap();
    let cli = agy(&rig, vec![install_backup(&rig)]);
    let install = format!("plugin install {}", rig.backup().display()).replace('\\', "/");

    let hubs: fn(&Path) = |folder| write_plugin(folder, Some(HUB_ID), "new");
    let not_whole: fn(&Path) = |folder| write_plugin(folder, None, "the");
    for now in [Some(hubs), None, Some(not_whole)] {
        std::fs::remove_dir_all(&folder).unwrap();
        if let Some(write) = now {
            write(&folder);
        }
        for _ in 0..2 {
            let before_runs = runs(&cli).len();
            rig.put_back().await.unwrap();
            assert_eq!(commands(&rig, &cli, before_runs), [&*install, LIST]);
            assert_eq!(tree_in(&folder), before);
            assert_eq!(rig.found().await, None);
            assert_eq!(rig.others().await.len(), 1);
        }
    }

    // The user's own is listed, then not, and the CLI fails; then it says it worked.
    let fails = || StateRule {
        changes: vec![],
        ..broken(install_backup(&rig), 1, "Error: not for me@x.example\n")
    };
    agy(&rig, vec![fails()]);
    let message = |result: Result<(), PluginError>| result.unwrap_err().message;
    assert_eq!(message(rig.put_back().await), "Error: not for [email]");
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(message(rig.put_back().await), "Error: not for [email]");
    hubs(&folder);
    let idle = StateRule {
        stdout: String::new(),
        exit_code: 0,
        stderr: String::new(),
        ..fails()
    };
    agy(&rig, vec![idle]);
    assert_eq!(
        message(rig.put_back().await),
        "agy plugin install had no effect"
    );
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

fn write(path: &Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn json_in(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn converts_a_packed_plugin() {
    let root = tempfile::tempdir().unwrap();
    let (dir, final_dir) = (root.path().join("tmp"), root.path().join("conv"));
    let manifest = json!({
        "name": "conv", "version": "1.2.3", "description": "Conversion sample",
        "author": {"name": "QA"},
    });
    let mcp = json!({"mcpServers": {
        "pkg": {
            "command": "npx",
            "args": ["-y", "some-server", "--root", "${CLAUDE_PLUGIN_ROOT}/data"],
            "env": {"A": "b", "HOME_DIR": "${CLAUDE_PLUGIN_ROOT}/home", "type": "kept"},
        },
        "typed": {"type": "stdio", "command": "uvx", "args": ["x"]},
        "web": {"type": "http", "url": "https://example.com/mcp"},
        "web2": {"url": "https://example.com/mcp2"},
    }});
    write(
        &dir.join(".claude-plugin/plugin.json"),
        &manifest.to_string(),
    );
    write(&dir.join(".mcp.json"), &mcp.to_string());
    write(&dir.join(MARKER_FILE), "{}");
    write(&dir.join("README.md"), "# conv");
    write(&dir.join("data/a.txt"), "a");
    write(
        &dir.join("skills/s/SKILL.md"),
        "Read ${CLAUDE_PLUGIN_ROOT}/data/a.txt",
    );
    let before = tree(&dir);

    Agy.plugins().convert(&dir, &final_dir).unwrap();

    assert_eq!(
        json_in(&dir.join("plugin.json")),
        json!({"description": "Conversion sample", "name": "conv", "version": "1.2.3"})
    );
    let at = |rest: &str| format!("{}{rest}", final_dir.display());
    assert_eq!(
        json_in(&dir.join("mcp_config.json")),
        json!({"mcpServers": {
            "pkg": {
                "command": "npx",
                "args": ["-y", "some-server", "--root", at("/data")],
                "env": {"A": "b", "HOME_DIR": at("/home"), "type": "kept"},
            },
            "typed": {"command": "uvx", "args": ["x"]},
            "web": {"serverUrl": "https://example.com/mcp"},
            "web2": {"serverUrl": "https://example.com/mcp2"},
        }})
    );
    let mut after = tree(&dir);
    for made in ["plugin.json", "mcp_config.json"] {
        after.remove(&dir.join(made)).unwrap();
    }
    assert_eq!(after, before);
}

#[test]
fn converts_what_is_there() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    write(
        &dir.join(".claude-plugin/plugin.json"),
        r#"{"name": "conv", "version": "1.2.3"}"#,
    );
    Agy.plugins().convert(dir, dir).unwrap();
    assert_eq!(
        json_in(&dir.join("plugin.json")),
        json!({"name": "conv", "version": "1.2.3"})
    );
    assert!(!dir.join("mcp_config.json").exists());
}

#[test]
fn a_plugin_that_cannot_be_converted() {
    let good = (r#"{"name": "conv"}"#, r#"{"mcpServers": {}}"#);
    // What is in the manifest, `.mcp.json`, a file that cannot be written, and the file named.
    for (manifest, mcp, blocked, named) in [
        (None, None, None, ".claude-plugin/plugin.json"),
        (Some("{"), None, None, ".claude-plugin/plugin.json"),
        (Some("[]"), None, None, ".claude-plugin/plugin.json"),
        (Some(good.0), Some("no"), None, ".mcp.json"),
        (Some(good.0), Some("{}"), None, ".mcp.json"),
        (
            Some(good.0),
            Some(good.1),
            Some("plugin.json"),
            "write plugin.json",
        ),
        (
            Some(good.0),
            Some(good.1),
            Some("mcp_config.json"),
            "write mcp_config.json",
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        for (file, content) in [(MANIFEST, manifest), (MCP_FILE, mcp)] {
            if let Some(content) = content {
                write(&dir.join(file), content);
            }
        }
        if let Some(blocked) = blocked {
            std::fs::create_dir(dir.join(blocked)).unwrap();
        }
        let message = Agy.plugins().convert(dir, dir).unwrap_err().message;
        assert!(message.contains(named), "{message}");
    }
}

fn exclude(dir: &Path, content: &str) {
    write(&dir.join(".agents/plugins.json"), content);
}

#[test]
fn excluded_up_to_the_top() {
    let root = tempfile::tempdir().unwrap();
    let top = root.path().join("repo");
    let cwd = top.join("a/b");
    std::fs::create_dir_all(&cwd).unwrap();
    exclude(&cwd, r#"{"exclude": ["low", "both"]}"#);
    exclude(&top.join("a"), r#"{"exclude": ["middle"]}"#);
    exclude(&top, r#"{"exclude": ["top", "both"]}"#);
    exclude(root.path(), r#"{"exclude": ["above"]}"#);
    let excluded = |cwd: &Path, top: &Path| Agy.plugins().excluded(cwd, top);
    assert_eq!(excluded(&cwd, &top), ["both", "low", "middle", "top"]);
    assert_eq!(excluded(&top, &top), ["both", "top"]);
    // `top` is not above `cwd`: only `cwd`.
    assert_eq!(excluded(&cwd, &root.path().join("other")), ["both", "low"]);
}

#[test]
fn excluded_reads_only_what_makes_sense() {
    let root = tempfile::tempdir().unwrap();
    let excluded = |dir: &Path| Agy.plugins().excluded(dir, dir);
    assert_eq!(excluded(root.path()), [""; 0]);
    assert_eq!(excluded(&root.path().join("missing")), [""; 0]);

    let padded = |len: usize| {
        let json = r#"{"exclude": ["a"]}"#;
        format!("{json}{}", " ".repeat(len - json.len()))
    };
    let max = MAX_PROJECT_FILE as usize;
    for (content, want) in [
        ("{", &[][..]),
        ("[]", &[]),
        (r#"{"exclude": "a"}"#, &[]),
        (r#"{"exclude": ["a", 1, null, ["b"], "c"]}"#, &["a", "c"]),
        (&padded(max), &["a"]),
        (&padded(max + 1), &[]),
    ] {
        exclude(root.path(), content);
        assert_eq!(excluded(root.path()), want, "{:.60}", content);
    }

    // A folder in its place.
    let folder = root.path().join("folder");
    std::fs::create_dir_all(folder.join(".agents/plugins.json")).unwrap();
    assert_eq!(excluded(&folder), [""; 0]);
}

#[cfg(unix)]
#[test]
fn excluded_opens_no_link_and_no_fifo() {
    let root = tempfile::tempdir().unwrap();
    let excluded = |dir: &Path| Agy.plugins().excluded(dir, dir);
    let real = root.path().join("real.json");
    write(&real, r#"{"exclude": ["a"]}"#);
    let linked = root.path().join("linked");
    std::fs::create_dir_all(linked.join(".agents")).unwrap();
    std::os::unix::fs::symlink(&real, linked.join(".agents/plugins.json")).unwrap();
    assert_eq!(excluded(&linked), [""; 0]);

    let piped = root.path().join("piped");
    std::fs::create_dir_all(piped.join(".agents")).unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(piped.join(".agents/plugins.json"))
        .status()
        .unwrap();
    assert!(made.success());
    let (done, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || done.send(Agy.plugins().excluded(&piped, &piped)));
    let names = answer.recv_timeout(std::time::Duration::from_secs(5));
    assert_eq!(names.unwrap(), [""; 0]);
}

const NAMES: &str = ".agents/plugins.json";
const JIRA: &str = ".agents/plugins/jira/";
const EXCLUDES_JIRA: &str = "{\n  \"exclude\": [\n    \"jira\"\n  ]\n}\n";

/// Packs `jira` and `wiki` anew, with the folders that turn them on.
fn pack(project: &ProjectRig, commit: &str) {
    for name in ["jira", "wiki"] {
        let on = project.folders.join("on").join(name);
        let on = on.join(".agents/plugins").join(name);
        for folder in [project.rig.store.join("plugins").join(name), on.clone()] {
            write_plugin(&folder, Some(HUB_ID), commit);
            let marker = folder.join(MARKER_FILE);
            let text = std::fs::read_to_string(&marker).unwrap();
            std::fs::write(marker, text.replace("0a1b2c3", commit)).unwrap();
        }
        std::fs::write(on.join("plugin.json"), "{}").unwrap();
    }
}

fn packed_project() -> ProjectRig {
    let project = ProjectRig::new(&Agy);
    pack(&project, "1111111");
    project
}

/// Whether the copy of `jira` is what turns it on, as a whole.
fn assert_copied(project: &ProjectRig) {
    let on = project.folders.join("on/jira/.agents/plugins/jira");
    let relative = |root: &Path| -> BTreeMap<PathBuf, Option<Vec<u8>>> {
        let all = tree(root).into_iter();
        all.map(|(path, content)| (path.strip_prefix(root).unwrap().to_path_buf(), content))
            .collect()
    };
    let copy = project.root.join(".agents/plugins/jira");
    assert_eq!(relative(&copy), relative(&on));
}

fn set_of(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| name.to_string()).collect()
}

#[test]
fn writes_a_project() {
    let project = packed_project();
    let none = Written::default();
    assert_eq!(project.write(&[], &none, &[]), none);

    let on = project.write(&[("jira", true)], &none, &[JIRA]);
    assert_copied(&project);
    assert_eq!(project.names_in(".agents"), ["plugins"]);
    let expected = Written {
        plugins: set_of(&["jira"]),
        folders: set_of(&[".agents", ".agents/plugins"]),
        copies: set_of(&[JIRA]),
        ..Written::default()
    };
    assert_eq!(on, expected);

    let off = project.write(&[("jira", false)], &on, &[NAMES, JIRA]);
    assert_eq!(project.text(NAMES).unwrap(), EXCLUDES_JIRA);
    assert_eq!(project.names_in(".agents"), ["plugins.json"]);
    let expected = Written {
        plugins: set_of(&["jira"]),
        files: [(NAMES.to_string(), true)].into(),
        folders: set_of(&[".agents"]),
        excluded: set_of(&["jira"]),
        ..Written::default()
    };
    assert_eq!(off, expected);
    let on = project.write(&[("jira", true)], &off, &[NAMES, JIRA]);
    assert_copied(&project);
    assert_eq!(project.names_in(".agents"), ["plugins"]);

    // The store has another by now.
    pack(&project, "2222222");
    let on = project.write(&[("jira", true)], &on, &[JIRA]);
    assert_copied(&project);
    let both = [("jira", true), ("wiki", false)];
    let both = project.write(&both, &on, &[NAMES]);
    assert_eq!(project.write(&[], &both, &[NAMES, JIRA]), none);
    assert!(project.names_in("").is_empty());

    // What the user excludes stays, also what the Hub would.
    let own = "{ \"exclude\": [\"own\", \"wiki\"] }";
    project.put(NAMES, own);
    let switches = [("jira", false), ("wiki", false)];
    let theirs = project.write(&switches, &none, &[NAMES]);
    let with = "{ \"exclude\": [\"own\", \"wiki\", \"jira\"] }";
    assert_eq!(project.text(NAMES).unwrap(), with);
    assert_eq!(theirs.excluded, set_of(&["jira"]));
    assert_eq!(theirs.files, [(NAMES.to_string(), false)].into());
    assert_eq!(project.write(&[], &theirs, &[NAMES]), none);
    assert_eq!(project.text(NAMES).unwrap(), own);
}

#[test]
fn leaves_nothing_behind() {
    let project = packed_project();
    let none = Written::default();
    for on in [true, false] {
        let path = if on { JIRA } else { NAMES };
        let ours = project.write(&[("jira", on)], &none, &[path]);
        assert_eq!(project.write(&[], &ours, &[path]), none);
        assert!(project.names_in("").is_empty());
    }
    // Someone else's things stay, and so does an empty file the Hub took nothing out of.
    project.put(".agents/plugins/own/SKILL.md", "own");
    project.put(NAMES, "{}");
    let ours = project.write(&[("jira", true)], &none, &[JIRA]);
    assert_eq!(project.write(&[], &ours, &[JIRA]), none);
    assert_eq!(project.names_in(".agents"), ["plugins", "plugins.json"]);
    assert_eq!(project.names_in(".agents/plugins"), ["own"]);

    // A copy is known by its marker, whatever was written down.
    project.write(&[("jira", true)], &none, &[JIRA]);
    assert_eq!(project.write(&[], &none, &[JIRA]), none);
    assert_eq!(project.names_in(".agents/plugins"), ["own"]);
}

#[test]
fn one_that_makes_no_sense() {
    let project = packed_project();
    let none = Written::default();
    for text in ["{", "{\"exclude\": \"jira\"}", "{\"exclude\": [1]}"] {
        project.put(NAMES, text);
        // What does not need the file is done.
        let switches = [("jira", false), ("wiki", true)];
        let not_written = project.try_write(&switches, &none).unwrap_err();
        assert_eq!(not_written.problem, ProjectProblem::Unreadable);
        assert_eq!(
            not_written.written.copies,
            set_of(&[".agents/plugins/wiki/"])
        );
        assert!(not_written.written.excluded.is_empty());
        assert_eq!(project.text(NAMES).unwrap(), text);
        project.try_write(&[], &not_written.written).unwrap();
    }
    // What the Hub wrote there is not forgotten.
    let before = Written {
        excluded: set_of(&["jira"]),
        ..Written::default()
    };
    let not_written = project.try_write(&[], &before).unwrap_err();
    assert_eq!(not_written.problem, ProjectProblem::Unreadable);
    assert_eq!(not_written.written.excluded, before.excluded);
}

#[test]
fn leaves_another_of_the_name() {
    let none = Written::default();
    let refused = |project: &ProjectRig, on: bool, before: &Written| {
        let not_written = project.try_write(&[("jira", on), ("wiki", on)], before);
        let not_written = not_written.unwrap_err();
        assert_eq!(not_written.problem, ProjectProblem::SameName);
        // The other plugin is as it is to be.
        assert_eq!(not_written.written.plugins, set_of(&["wiki"]));
        *not_written.written
    };
    // In the user's agy: also what was written before it came.
    let project = packed_project();
    let ours = project.write(&[("jira", false)], &none, &[NAMES]);
    write_plugin(&installed(&project.rig, "jira"), None, "own");
    let before = tree(&installed(&project.rig, "jira"));
    let wiki = refused(&project, false, &ours);
    assert!(!project.text(NAMES).unwrap().contains("jira"));
    refused(&project, true, &wiki);
    assert_eq!(project.names_in(".agents/plugins"), ["wiki"]);
    assert_eq!(tree(&installed(&project.rig, "jira")), before);

    // In the project, from nobody or from another Hub, whatever the case of its name.
    for (name, hub) in [("jira", None), ("Jira", Some("01JOTHER"))] {
        let project = packed_project();
        let own = project.root.join(".agents/plugins").join(name);
        write_plugin(&own, hub, "own");
        let before = tree(&own);
        let wiki = refused(&project, true, &none);
        refused(&project, false, &wiki);
        assert_eq!(tree(&own), before);
    }

    // The user excludes it.
    let project = packed_project();
    project.put(NAMES, "{\"exclude\": [\"jira\"]}");
    refused(&project, true, &none);
    assert_eq!(project.names_in(".agents/plugins"), ["wiki"]);
    assert_eq!(project.text(NAMES).unwrap(), "{\"exclude\": [\"jira\"]}");
}

#[test]
fn a_copy_that_is_not_ready() {
    let project = packed_project();
    let none = Written::default();
    let old = project.write(&[("jira", true)], &none, &[JIRA]);
    let copy = tree(&project.root);
    std::fs::remove_dir_all(project.folders.join("on/jira")).unwrap();
    let marker = project.rig.store.join("plugins/jira").join(MARKER_FILE);
    let text = std::fs::read_to_string(&marker).unwrap();
    std::fs::write(&marker, text.replace("1111111", "2222222")).unwrap();
    let not_written = project.try_write(&[("jira", true)], &old).unwrap_err();
    assert_eq!(not_written.problem.code(), "failed");
    // The older one serves.
    assert_eq!(*not_written.written, old);
    assert_eq!(tree(&project.root), copy);
}

#[test]
fn what_git_tracks_stays() {
    let mut project = packed_project();
    let none = Written::default();
    let ours = project.write(&[("jira", true)], &none, &[JIRA]);
    project.put(NAMES, "{}");
    project.tracked = set_of(&[JIRA, NAMES]);
    let before = tree(&project.root);
    let not_written = project.try_write(&[("jira", false)], &ours).unwrap_err();
    assert_eq!(not_written.problem, ProjectProblem::Tracked);
    assert_eq!(*not_written.written, ours);
    assert_eq!(tree(&project.root), before);
}

#[test]
fn a_link_is_not_followed() {
    let none = Written::default();
    for at in [".agents", ".agents/plugins", ".agents/plugins/jira"] {
        let project = packed_project();
        let outside = project.rig.dir.path().join("outside");
        // It looks like the Hub's, and old.
        for folder in ["jira", "plugins/jira", "."] {
            write_plugin(&outside.join(folder), Some(HUB_ID), "old");
        }
        let before = tree(&outside);
        std::fs::create_dir_all(project.root.join(at).parent().unwrap()).unwrap();
        assert!(link(&outside, &project.root.join(at)));
        for on in [true, false] {
            let not_written = project.try_write(&[("jira", on)], &none).unwrap_err();
            assert_eq!(not_written.problem, ProjectProblem::Link, "{at}");
            assert_eq!(*not_written.written, none, "{at}");
        }
        let _ = project.try_write(&[], &none);
        assert_eq!(tree(&outside), before, "{at}");
    }
}

#[tokio::test]
async fn lists_what_a_project_has() {
    let project = ProjectRig::new(&Agy);
    let cli = project.rig.cli(&[]);
    assert_eq!(project.list().await.unwrap(), []);

    let folder = |name: &str| project.root.join(".agents/plugins").join(name);
    write_plugin(&folder("team"), None, "");
    project.put(
        ".agents/plugins/team/plugin.json",
        r#"{"version": "1.2.0"}"#,
    );
    write_plugin(&folder("ours"), Some(HUB_ID), "");
    write_plugin(&folder("neighbour"), Some("01JANOTHERHUB"), "");
    write_plugin(&folder("off"), None, "");
    project.put(".agents/plugins/off/plugin.json", "[");
    project.put(".agents/plugins/file", "");
    let away = project.rig.dir.path().join("away");
    write_plugin(&away, None, "");
    link(&away, &folder("linked"));
    project.put(".agents/plugins.json", r#"{"exclude": ["off", "ours"]}"#);

    let copy = |name: &str, version: Option<&str>, enabled| ProjectCopy {
        found: Found {
            name: name.into(),
            marketplace: None,
            version: version.map(str::to_string),
            enabled,
            ours: false,
            from_other_hub: false,
            packed: None,
            error: None,
        },
        files: Vec::new(),
    };
    let mut neighbour = copy("neighbour", None, true);
    neighbour.found.from_other_hub = true;
    neighbour.found.packed = Marker::read(&folder("neighbour"));
    assert!(neighbour.found.packed.is_some());
    assert_eq!(
        project.list().await.unwrap(),
        [
            neighbour,
            copy("off", None, false),
            copy("team", Some("1.2.0"), true),
        ]
    );

    // They are files of the project: not the Hub's to remove.
    assert!(project.remove_copy().await.is_err());
    assert!(runs(&cli).is_empty());

    // The way there is a link.
    let agents = project.root.join(".agents");
    let moved = project.rig.dir.path().join("agents");
    std::fs::rename(&agents, &moved).unwrap();
    link(&moved, &agents);
    assert_eq!(project.list().await.unwrap(), []);
}
