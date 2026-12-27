//! Codex's plugins against a fake `codex` that changes a `config.toml` of its own, its output
//! taken from codex-cli 0.180.0.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use hub_agent_base::adapters::plugins::testing::{
    DEMO, HUB_ID, MARKET, ProjectRig, Rig, assert_same_folder, check_limits, runs,
};
use hub_agent_base::plugins::MARKER_FILE;
use hub_platform::testing::{Change, StateRule};

use super::*;

const ADD_STORE: &str = "plugin marketplace add <store> --json";
const REMOVE_STORE: &str = "plugin marketplace remove alweice-hub-a1b2c3 --json";
const ADD: &str = "plugin add demo@alweice-hub-a1b2c3 --json";
const REMOVE: &str = "plugin remove demo@alweice-hub-a1b2c3 --json";
const SERVER: &str = "app-server";

fn fixture(name: &str) -> String {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    hub_agent_base::adapters::plugins::testing::fixture(&folder, name)
}

fn sample(name: &str) -> String {
    fixture(&format!("codex/plugins/{name}"))
}

/// Someone else's plugin called `demo`, in `config.toml`.
const OTHER_DEMO: &str = "\n[plugins.\"demo@team\"]\nenabled = true\n";

/// `config.toml` with the Hub's `demo` (`None`: not installed) and `rest`.
fn config(demo: Option<bool>, rest: &str) -> String {
    let all = sample("config.toml");
    let (store, _) = all.split_once("[plugins").unwrap();
    match demo {
        None => format!("{store}{rest}"),
        Some(on) => all.replace("enabled = true", &format!("enabled = {on}")) + rest,
    }
}

/// The rig's account folder.
fn folder(rig: &Rig) -> PathBuf {
    dir_path(&Codex, &rig.ctx().env.home, rig.ctx().dir)
}

fn copies(rig: &Rig) -> PathBuf {
    folder(rig).join("plugins/cache").join(MARKET).join("demo")
}

/// Makes the folder `copy` an hour older than one made now.
fn make_older(copy: &Path) {
    let hour_ago = SystemTime::now() - Duration::from_secs(3600);
    let ms = hour_ago.duration_since(SystemTime::UNIX_EPOCH).unwrap();
    hub_platform::set_modified(copy, ms.as_millis() as i64).unwrap();
}

/// Puts the marker of a packing of `commit` into the plugin folder `dir`.
fn write_marker(dir: &Path, commit: &str) {
    let marker = json!({
        "plugin": "demo",
        "marketplace": "01JMARKET",
        "marketplaceName": "qa",
        "commit": commit,
        "packedAt": "2026-12-24T16:18:28Z",
        "hub": HUB_ID,
    });
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(MARKER_FILE), marker.to_string()).unwrap();
}

fn write_config(rig: &Rig, text: &str) {
    std::fs::create_dir_all(folder(rig)).unwrap();
    std::fs::write(folder(rig).join("config.toml"), text).unwrap();
}

fn plugin(verb: &str) -> StateRule {
    StateRule::args(&["plugin", verb, DEMO, "--json"])
}

fn add_store(rig: &Rig) -> StateRule {
    let store = rig.store.to_str().unwrap();
    StateRule::args(&["plugin", "marketplace", "add", store, "--json"])
}

/// The line that switches the Hub's `demo`.
fn write_line(on: bool) -> StateRule {
    let value = format!("\"value\":{on}");
    StateRule::line(&[
        r#""method":"config/value/write""#,
        r#""keyPath":"plugins.\"demo@alweice-hub-a1b2c3\".enabled""#,
        r#""mergeStrategy":"replace""#,
        &value,
    ])
}

/// A `codex` for an account whose `config.toml` holds the Hub's `demo` as `demo` says, and
/// `rest`. `first` goes before its own rules.
fn codex(rig: &Rig, demo: Option<bool>, rest: &str, first: Vec<StateRule>) -> PathBuf {
    write_config(rig, &config(demo, rest));
    let to = |demo| Change::Write(folder(rig).join("config.toml"), config(demo, rest));
    let initialize = fixture("codex/initialize.json");
    let mut rules = first;
    rules.extend([
        StateRule {
            stdout: sample("marketplace_add.json"),
            ..add_store(rig)
        },
        StateRule {
            changes: vec![
                to(Some(true)),
                Change::Copy {
                    from: rig.store.join("plugins/demo"),
                    to: copies(rig).join("1.0.0"),
                },
            ],
            stdout: sample("add.json"),
            stderr: "WARNING: something else\n".into(),
            ..plugin("add")
        },
        StateRule {
            changes: vec![to(None), Change::Remove(copies(rig))],
            stdout: sample("remove.json"),
            ..plugin("remove")
        },
        StateRule {
            reads_stdin: true,
            ..StateRule::args(&["app-server"])
        },
        StateRule {
            stdout: format!("{{\"id\":{{{{id}}}},\"result\":{}}}\n", initialize.trim()),
            ..StateRule::line(&[r#""method":"initialize""#])
        },
    ]);
    rules.extend([true, false].map(|on| StateRule {
        changes: vec![to(Some(on))],
        stdout: sample("config_write.jsonl"),
        ..write_line(on)
    }));
    rig.cli(&rules)
}

#[test]
fn usable_servers() {
    let usable = |servers: &[Value]| {
        let named = servers.iter().enumerate();
        let mcp = named.map(|(i, s)| (i.to_string(), s.clone())).collect();
        Codex.plugins().usable(&mcp)
    };
    let http = json!({"type": "http", "url": "https://x.example"});
    let rooted = json!({"command": "npx", "args": ["${CLAUDE_PLUGIN_ROOT}/x"]});
    assert!(usable(&[]));
    assert!(usable(&[http.clone(), json!({"command": "uvx"})]));
    assert!(!usable(&[http, json!({"command": "node"})]));
    assert!(!usable(&[rooted]));
    assert!(usable(&[json!({"url": "https://x.example"})]));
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
    let rig = Rig::new(&Codex);
    let rest = "\n[plugins.\"tools@team\"]\nenabled = false\n";
    write_config(&rig, &config(Some(true), rest));
    let old = copies(&rig).join("9.0.0");
    let new = copies(&rig).join("10.0.0");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::create_dir_all(&new).unwrap();
    std::fs::write(copies(&rig).join("a-file"), "").unwrap();
    make_older(&old);
    assert_eq!(
        rig.list().await.unwrap(),
        [
            Found {
                name: "demo".into(),
                marketplace: Some(MARKET.into()),
                version: Some("10.0.0".into()),
                enabled: true,
                ours: true,
                from_other_hub: false,
                packed: None,
                error: None,
            },
            Found {
                name: "tools".into(),
                marketplace: Some("team".into()),
                version: None,
                enabled: false,
                ours: false,
                from_other_hub: false,
                packed: None,
                error: None,
            },
        ]
    );
}

#[tokio::test]
async fn reads_the_marker_of_the_copy() {
    let rig = Rig::new(&Codex);
    write_config(&rig, &config(Some(true), ""));
    assert_eq!(rig.found().await.unwrap().packed, None);

    let (old, new) = (copies(&rig).join("2.0.0"), copies(&rig).join("1.0.0"));
    write_marker(&old, "0a1b2c3");
    write_marker(&new, "4d5e6f7");
    make_older(&old);
    let demo = rig.found().await.unwrap();
    assert_eq!(demo.version.as_deref(), Some("1.0.0"));
    let packed = demo.packed.unwrap();
    assert_eq!((&*packed.commit, &*packed.hub), ("4d5e6f7", HUB_ID));

    // Never the marker of a copy other than the one the version is of.
    std::fs::write(new.join(MARKER_FILE), "{").unwrap();
    assert_eq!(rig.found().await.unwrap().packed, None);
    std::fs::remove_file(new.join(MARKER_FILE)).unwrap();
    make_older(&old);
    let demo = rig.found().await.unwrap();
    assert_eq!(
        (demo.version.as_deref(), demo.packed),
        (Some("1.0.0"), None)
    );
}

#[tokio::test]
async fn a_version_the_hub_made_up() {
    for (folder, version) in [("0.0.0-g2de0088", None), ("0.0.0", Some("0.0.0"))] {
        let rig = Rig::new(&Codex);
        write_config(&rig, &config(Some(true), ""));
        std::fs::create_dir_all(copies(&rig).join(folder)).unwrap();
        assert_eq!(rig.found().await.unwrap().version.as_deref(), version);
    }
}

#[tokio::test]
async fn knows_another_hubs_plugins() {
    let rig = Rig::new(&Codex);
    let rest = "\n[plugins.\"demo@alweice-hub-ffffff\"]\n\n[plugins.\"demo@team\"]\n";
    write_config(&rig, &config(Some(true), rest));
    let found = rig.list().await.unwrap();
    let mut flags: Vec<_> = found
        .iter()
        .map(|p| (p.marketplace.as_deref().unwrap(), p.ours, p.from_other_hub))
        .collect();
    flags.sort_unstable();
    assert_eq!(
        flags,
        [
            (MARKET, true, false),
            ("alweice-hub-ffffff", false, true),
            ("team", false, false),
        ]
    );
}

#[tokio::test]
async fn reads_config_toml() {
    let mut rig = Rig::new(&Codex);
    assert_eq!(rig.list().await.unwrap(), []);

    write_config(&rig, "model = \"x\"\n");
    assert_eq!(rig.list().await.unwrap(), []);

    write_config(&rig, "[plugins.\"demo@alweice-hub-a1b2c3\"]\n");
    assert_eq!(rig.demo().await, Some(true));

    write_config(&rig, "key = secret-value oops\n");
    let message = rig.list().await.unwrap_err().message;
    assert!(
        message.starts_with("couldn't read config.toml: "),
        "{message}"
    );
    assert!(!message.contains("secret-value"), "{message}");

    // Another account has its own.
    rig.account = Some(rig.dir.path().join("other"));
    write_config(&rig, &config(Some(false), ""));
    assert_eq!(rig.demo().await, Some(false));
}

#[tokio::test]
async fn it_gives_up_at_the_limits() {
    // The list is read from here: without either plugin nothing would be asked of the CLI.
    check_limits(&Codex, false, |rig| {
        write_config(rig, &config(Some(true), OTHER_DEMO));
    })
    .await;
}

#[tokio::test]
async fn turn_on_installs() {
    for reinstall in [false, true] {
        let rig = Rig::new(&Codex);
        let cli = codex(&rig, None, "", vec![]);
        rig.turn_on(reinstall).await.unwrap();
        assert_eq!(rig.commands(&cli, 0), [ADD_STORE, ADD]);
        assert_eq!(rig.demo().await, Some(true));
    }
}

#[tokio::test]
async fn turn_on_enables() {
    let rig = Rig::new(&Codex);
    let cli = codex(&rig, Some(false), "", vec![]);
    rig.turn_on(false).await.unwrap();
    assert_eq!(rig.commands(&cli, 0), [SERVER]);
    assert_eq!(rig.demo().await, Some(true));
}

#[tokio::test]
async fn turn_on_twice() {
    let rig = Rig::new(&Codex);
    let cli = codex(&rig, Some(true), "", vec![]);
    rig.turn_on(false).await.unwrap();
    assert_eq!(rig.commands(&cli, 0), [SERVER]);
}

#[tokio::test]
async fn the_store_moved() {
    let rig = Rig::new(&Codex);
    let elsewhere = rig.state("elsewhere");
    let moved = |stays: bool| {
        let gone = (!stays).then(|| Change::Remove(elsewhere.clone()));
        vec![
            StateRule {
                exists: vec![elsewhere.clone()],
                stderr: format!("WARNING: old\n{}", sample("marketplace_add_moved.txt")),
                exit_code: 1,
                ..add_store(&rig)
            },
            StateRule {
                changes: gone.into_iter().collect(),
                ..StateRule::args(&["plugin", "marketplace", "remove", MARKET, "--json"])
            },
        ]
    };
    rig.set_state(&["elsewhere"]);
    let cli = codex(&rig, None, "", moved(false));
    rig.turn_on(false).await.unwrap();
    assert_eq!(
        rig.commands(&cli, 0),
        [ADD_STORE, REMOVE_STORE, ADD_STORE, ADD]
    );
    assert_eq!(rig.demo().await, Some(true));

    // Only once.
    rig.set_state(&["elsewhere"]);
    codex(&rig, None, "", moved(true));
    let before = runs(&cli).len();
    let message = rig.turn_on(false).await.unwrap_err().message;
    assert!(message.contains("different source"), "{message}");
    assert_eq!(
        rig.commands(&cli, before),
        [ADD_STORE, REMOVE_STORE, ADD_STORE]
    );
}

#[tokio::test]
async fn reinstall_takes_the_new_content() {
    for on in [true, false] {
        let rig = Rig::new(&Codex);
        let cli = codex(&rig, Some(on), "", vec![]);
        let copy = copies(&rig).join("1.0.0");
        std::fs::create_dir_all(&copy).unwrap();
        std::fs::write(copy.join("SKILL.md"), "old").unwrap();
        std::fs::write(rig.store.join("plugins/demo/SKILL.md"), "new").unwrap();
        rig.turn_on(true).await.unwrap();
        assert_eq!(rig.commands(&cli, 0), [ADD_STORE, ADD]);
        assert_eq!(rig.demo().await, Some(true));
        assert_eq!(std::fs::read(copy.join("SKILL.md")).unwrap(), b"new");
    }
}

#[tokio::test]
async fn turn_off_ends_off() {
    let rig = Rig::new(&Codex);
    let cli = codex(&rig, Some(true), "", vec![]);
    rig.turn_off().await.unwrap();
    assert_eq!(rig.commands(&cli, 0), [SERVER]);
    assert_eq!(rig.demo().await, Some(false));

    // Codex would write down one that is not installed, too: it is not asked to.
    for (demo, commands) in [(Some(false), &[SERVER][..]), (None, &[])] {
        write_config(&rig, &config(demo, ""));
        let before = runs(&cli).len();
        rig.turn_off().await.unwrap();
        assert_eq!(rig.commands(&cli, before), commands);
        assert_eq!(rig.demo().await, demo);
    }
}

#[tokio::test]
async fn remove_ends_gone() {
    let rig = Rig::new(&Codex);
    let cli = codex(&rig, Some(true), "", vec![]);
    rig.remove().await.unwrap();
    assert_eq!(rig.commands(&cli, 0), [REMOVE]);
    assert_eq!(rig.demo().await, None);

    let before = runs(&cli).len();
    rig.remove().await.unwrap();
    assert!(rig.commands(&cli, before).is_empty());
}

#[tokio::test]
async fn another_source_is_left_alone() {
    let rig = Rig::new(&Codex);
    let cli = codex(&rig, None, OTHER_DEMO, vec![]);
    for reinstall in [false, true] {
        let before = runs(&cli).len();
        assert_eq!(
            rig.turn_on(reinstall).await.unwrap_err().message,
            "a plugin named demo from another source (team) is already installed"
        );
        assert_eq!(rig.commands(&cli, before), [ADD_STORE]);
    }
    let before = runs(&cli).len();
    assert_eq!(
        rig.turn_off().await.unwrap_err().message,
        "a plugin named demo from another source (team) is already installed"
    );
    rig.remove().await.unwrap();
    assert!(rig.commands(&cli, before).is_empty());
    assert_eq!(rig.demo().await, None);

    // Both are installed.
    let theirs = rig.others().await;
    assert_eq!(theirs.len(), 1);
    write_config(&rig, &config(Some(false), OTHER_DEMO));
    let before = runs(&cli).len();
    rig.turn_on(false).await.unwrap();
    assert_eq!(rig.commands(&cli, before), [SERVER]);
    assert_eq!(rig.demo().await, Some(true));
    assert_eq!(rig.others().await, theirs);
    rig.turn_off().await.unwrap();
    assert_eq!(rig.demo().await, Some(false));
    assert_eq!(rig.others().await, theirs);
    rig.remove().await.unwrap();
    assert_eq!(rig.demo().await, None);
    assert_eq!(rig.others().await, theirs);
}

#[tokio::test]
async fn a_change_that_fails() {
    let rig = Rig::new(&Codex);
    let failing = || {
        let run = ["add", "remove"].map(|verb| StateRule {
            stderr: "WARNING: old\nError: not for me@x.example\n".into(),
            exit_code: 1,
            ..plugin(verb)
        });
        let refused = [true, false].map(|on| StateRule {
            stdout: "{\"id\":{{id}},\"error\":{\"code\":-32600,\"message\":\"Error: not for \
                     me@x.example\"}}\n"
                .into(),
            ..write_line(on)
        });
        run.into_iter().chain(refused).collect::<Vec<_>>()
    };
    let said = Err(PluginError {
        message: "Error: not for [email]".into(),
    });
    codex(&rig, None, "", failing());
    assert_eq!(rig.turn_on(false).await, said);
    codex(&rig, Some(false), "", failing());
    assert_eq!(rig.turn_on(false).await, said);
    codex(&rig, Some(true), "", failing());
    // It is on, but not known to be the new content.
    assert_eq!(rig.turn_on(true).await, said);
    assert_eq!(rig.turn_off().await, said);
    assert_eq!(rig.remove().await, said);
}

#[tokio::test]
async fn success_is_checked() {
    let rig = Rig::new(&Codex);
    let idle = || {
        let written = [true, false].map(|on| StateRule {
            stdout: sample("config_write.jsonl"),
            ..write_line(on)
        });
        let run = [plugin("add"), plugin("remove")];
        run.into_iter().chain(written).collect::<Vec<_>>()
    };
    let message = |result: Result<(), PluginError>| result.unwrap_err().message;
    codex(&rig, None, "", idle());
    assert_eq!(
        message(rig.turn_on(false).await),
        "codex plugin add had no effect"
    );
    codex(&rig, Some(false), "", idle());
    assert_eq!(
        message(rig.turn_on(false).await),
        "codex config/value/write had no effect"
    );
    codex(&rig, Some(true), "", idle());
    assert_eq!(
        message(rig.turn_off().await),
        "codex config/value/write had no effect"
    );
    assert_eq!(
        message(rig.remove().await),
        "codex plugin remove had no effect"
    );
}

#[tokio::test]
async fn install_copy_takes_the_stores_content() {
    for (demo, rest) in [
        (None, OTHER_DEMO),
        (Some(false), OTHER_DEMO),
        (Some(true), ""),
    ] {
        let rig = Rig::new(&Codex);
        let cli = codex(&rig, demo, rest, vec![]);
        write_marker(&rig.store.join("plugins/demo"), "4d5e6f7");
        if demo.is_some() {
            write_marker(&copies(&rig).join("1.0.0"), "0a1b2c3");
        }
        let theirs = rig.others().await;
        for _ in 0..2 {
            let before = runs(&cli).len();
            rig.install_copy().await.unwrap();
            assert_eq!(rig.commands(&cli, before), [ADD_STORE, ADD]);
            let found = rig.found().await.unwrap();
            assert_eq!(found.packed, Some(rig.store_marker()));
            // As Codex leaves it, also when it was off.
            assert!(found.enabled);
            assert_eq!(rig.others().await, theirs);
        }
    }
}

#[tokio::test]
async fn install_copy_that_fails() {
    let rig = Rig::new(&Codex);
    let copy = copies(&rig).join("1.0.0");
    let add = |exit_code, stderr: &str| StateRule {
        stderr: stderr.into(),
        exit_code,
        ..plugin("add")
    };
    let no = "Error: not for me@x.example\n";
    write_marker(&rig.store.join("plugins/demo"), "4d5e6f7");
    write_marker(&copy, "0a1b2c3");
    for (rule, said) in [
        (add(1, no), "Error: not for [email]"),
        (add(0, ""), "codex plugin add had no effect"),
    ] {
        codex(&rig, Some(true), "", vec![rule]);
        assert_eq!(rig.install_copy().await.unwrap_err().message, said);
    }

    // What counts is the content, not how the CLI ended.
    write_marker(&copy, "4d5e6f7");
    codex(&rig, Some(true), "", vec![add(1, no)]);
    rig.install_copy().await.unwrap();

    // Without a marker in the store nothing tells whether the copy is that one.
    std::fs::remove_file(rig.store.join("plugins/demo").join(MARKER_FILE)).unwrap();
    codex(&rig, Some(true), "", vec![]);
    assert!(rig.install_copy().await.is_err());
}

#[tokio::test]
async fn set_on_leaves_it_so() {
    let rig = Rig::new(&Codex);
    let cli = codex(&rig, None, OTHER_DEMO, vec![]);
    let theirs = rig.others().await;
    for (demo, on, commands) in [
        (Some(false), true, &[SERVER][..]),
        (Some(true), false, &[SERVER]),
        (Some(true), true, &[]),
        (Some(false), false, &[]),
        (None, false, &[]),
    ] {
        write_config(&rig, &config(demo, OTHER_DEMO));
        let before = runs(&cli).len();
        rig.set_on(on).await.unwrap();
        assert_eq!(rig.commands(&cli, before), commands);
        assert_eq!(rig.demo().await, demo.map(|_| on));
        assert_eq!(rig.others().await, theirs);
    }
    write_config(&rig, &config(None, OTHER_DEMO));
    let before = runs(&cli).len();
    assert_eq!(
        rig.set_on(true).await.unwrap_err().message,
        "the Hub's plugin demo is not installed"
    );
    assert!(rig.commands(&cli, before).is_empty());

    let refused = r#"{"id":{{id}},"error":{"code":-32600,"message":"not for me@x.example"}}"#;
    for (stdout, said) in [
        (format!("{refused}\n"), "not for [email]"),
        (
            sample("config_write.jsonl"),
            "codex config/value/write had no effect",
        ),
    ] {
        for on in [true, false] {
            let rule = StateRule {
                stdout: stdout.clone(),
                ..write_line(on)
            };
            codex(&rig, Some(!on), "", vec![rule]);
            assert_eq!(rig.set_on(on).await.unwrap_err().message, said);
        }
    }
}

const REMOVE_OWN: &str = "plugin remove demo@team --json";

#[tokio::test]
async fn remove_own_leaves_the_rest() {
    let rig = Rig::new(&Codex);
    let elsewhere = "\n[plugins.\"demo@elsewhere\"]\nenabled = true\n";
    let without = config(Some(false), elsewhere);
    let rule = StateRule {
        changes: vec![Change::Write(
            folder(&rig).join("config.toml"),
            without.clone(),
        )],
        ..StateRule::args(&["plugin", "remove", "demo@team", "--json"])
    };
    write_config(&rig, &without);
    let left = rig.list().await.unwrap();
    assert_eq!(left.len(), 2);

    let rest = format!("{elsewhere}{OTHER_DEMO}");
    let cli = codex(&rig, Some(false), &rest, vec![rule]);
    assert_eq!(rig.list().await.unwrap().len(), 3);
    rig.remove_own().await.unwrap();
    assert_eq!(rig.commands(&cli, 0), [REMOVE_OWN]);
    assert_eq!(rig.list().await.unwrap(), left);

    rig.remove_own().await.unwrap();
    assert_eq!(rig.commands(&cli, 0), [REMOVE_OWN]);
}

#[tokio::test]
async fn remove_own_that_fails() {
    let rig = Rig::new(&Codex);
    for (exit_code, stderr, said) in [
        (1, "Error: not for me@x.example\n", "Error: not for [email]"),
        (0, "", "codex plugin remove had no effect"),
    ] {
        let rule = StateRule {
            stderr: stderr.into(),
            exit_code,
            ..StateRule::args(&["plugin", "remove", "demo@team", "--json"])
        };
        codex(&rig, Some(true), OTHER_DEMO, vec![rule]);
        assert_eq!(rig.remove_own().await.unwrap_err().message, said);
    }
}

#[tokio::test]
async fn backups_are_refused() {
    let rig = Rig::new(&Codex);
    let cli = codex(&rig, None, OTHER_DEMO, vec![]);
    assert!(rig.back_up().await.is_err());
    assert!(rig.put_back().await.is_err());
    assert!(runs(&cli).is_empty());
    assert!(!rig.backup().exists());
}

#[tokio::test]
async fn runs_in_the_work_folder() {
    let mut rig = Rig::new(&Codex);
    let cli = codex(&rig, Some(true), "", vec![]);
    assert!(!rig.work.exists());
    // The app-server, then an ordinary command.
    rig.turn_off().await.unwrap();
    rig.remove().await.unwrap();
    let default = runs(&cli).len();
    let account = rig.dir.path().join("work-account");
    rig.account = Some(account.clone());
    codex(&rig, Some(true), "", vec![]);
    rig.turn_off().await.unwrap();
    rig.remove().await.unwrap();
    let runs = runs(&cli);
    assert_eq!((default, runs.len()), (2, 4));
    for (i, run) in runs.iter().enumerate() {
        assert_same_folder(&run.cwd, &rig.work);
        let dir = run.env.get("CODEX_HOME").map(PathBuf::from);
        assert_eq!(dir, (i >= default).then(|| account.clone()));
    }

    // One from the environment the Hub was started in goes.
    let mut cmd = Command::new("x");
    CODEX_PLUGINS.0.set_env(&mut cmd, None);
    let envs: Vec<_> = cmd.as_std().get_envs().collect();
    assert_eq!(envs, [(OsStr::new("CODEX_HOME"), None)]);
}

#[tokio::test]
async fn without_the_cli() {
    let rig = Rig::new(&Codex);
    let hint = Err(PluginError {
        message: "codex not found on PATH. Install it, then refresh.".into(),
    });
    assert_eq!(rig.turn_on(true).await, hint);
    // What is installed is known without it, but not changed.
    write_config(&rig, &config(Some(true), ""));
    assert_eq!(rig.demo().await, Some(true));
    assert_eq!(rig.turn_off().await, hint);
}

const PROJECT_CONFIG: &str = ".codex/config.toml";

#[test]
fn writes_a_project() {
    let project = ProjectRig::new(&Codex);
    let none = Written::default();
    assert_eq!(project.write(&[], &none, &[]), none);

    let ours = project.write(&[("jira", true), ("wiki", false)], &none, &[PROJECT_CONFIG]);
    let text = "[plugins.\"jira@alweice-hub-a1b2c3\"]\nenabled = true\n\n[plugins.\"wiki@alweice-hub-a1b2c3\"]\nenabled = false\n";
    assert_eq!(project.text(PROJECT_CONFIG).unwrap(), text);
    let expected = Written {
        plugins: ["jira", "wiki"].map(String::from).into(),
        files: [(PROJECT_CONFIG.to_string(), true)].into(),
        folders: [".codex".to_string()].into(),
        ..Written::default()
    };
    assert_eq!(ours, expected);

    // A file of the user's, with plugins of others in it.
    let own = "# ours\r\nmodel = \"x\" # why\r\n\r\n[plugins.\"jira@team\"]\r\nenabled = false\r\n";
    project.put(PROJECT_CONFIG, own);
    let theirs = project.write(&[("jira", true)], &none, &[PROJECT_CONFIG]);
    let with = format!("{own}\r\n[plugins.\"jira@alweice-hub-a1b2c3\"]\r\nenabled = true\r\n");
    assert_eq!(project.text(PROJECT_CONFIG).unwrap(), with);
    assert_eq!(theirs.files, [(PROJECT_CONFIG.to_string(), false)].into());
    let off = project.write(&[("jira", false)], &theirs, &[PROJECT_CONFIG]);
    let with_off = with.replace("enabled = true", "enabled = false");
    assert_eq!(project.text(PROJECT_CONFIG).unwrap(), with_off);
    assert_eq!(project.write(&[], &off, &[PROJECT_CONFIG]), none);
    assert_eq!(project.text(PROJECT_CONFIG).unwrap(), own);
}

#[test]
fn leaves_nothing_behind() {
    let project = ProjectRig::new(&Codex);
    let none = Written::default();
    let ours = project.write(&[("jira", true)], &none, &[PROJECT_CONFIG]);
    assert_eq!(project.write(&[], &ours, &[PROJECT_CONFIG]), none);
    assert!(project.names_in("").is_empty());

    project.put(PROJECT_CONFIG, "# mine\n");
    let ours = project.write(&[("jira", true)], &none, &[PROJECT_CONFIG]);
    assert_eq!(project.write(&[], &ours, &[PROJECT_CONFIG]), none);
    assert_eq!(project.text(PROJECT_CONFIG).unwrap(), "# mine\n");
}

#[test]
fn one_that_makes_no_sense() {
    let project = ProjectRig::new(&Codex);
    let none = Written::default();
    for text in ["a = ", "plugins = 1\n", "a = 1\na = 2\n"] {
        project.put(PROJECT_CONFIG, text);
        for switches in [&[("jira", true)][..], &[]] {
            let not_written = project.try_write(switches, &none).unwrap_err();
            assert_eq!(not_written.problem, ProjectProblem::Unreadable);
            assert_eq!(project.text(PROJECT_CONFIG).unwrap(), text);
        }
    }
}

#[test]
fn whether_a_project_is_trusted() {
    let mut project = ProjectRig::new(&Codex);
    let root = project.root.to_str().unwrap().to_string();
    let is_untrusted = |project: &ProjectRig| {
        let driver = project.rig.kind.plugins();
        driver.is_untrusted(project.rig.ctx(), &project.root)
    };
    assert!(is_untrusted(&project));
    let account = project.rig.dir.path().join("account");
    std::fs::create_dir(&account).unwrap();
    project.rig.account = Some(account.clone());
    let level = |root: &str, level: &str| {
        let text = format!("[projects.'{root}']\ntrust_level = \"{level}\"\n");
        std::fs::write(account.join(CONFIG_FILE), text).unwrap();
    };
    level("/elsewhere", "trusted");
    assert!(is_untrusted(&project));
    level(&root, "untrusted");
    assert!(is_untrusted(&project));
    level(&root, "trusted");
    assert!(!is_untrusted(&project));
    let ignores_case = hub_platform::dir_key(Path::new("A")) == "a";
    level(&root.to_uppercase(), "trusted");
    assert_eq!(is_untrusted(&project), !ignores_case);
    level(&format!(r"\\?\{root}"), "trusted");
    assert!(!is_untrusted(&project));
    std::fs::write(account.join(CONFIG_FILE), "projects = ").unwrap();
    assert!(is_untrusted(&project));
}
