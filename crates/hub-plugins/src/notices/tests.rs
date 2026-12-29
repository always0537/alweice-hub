use super::*;
use crate::alone::Alone;
use crate::auto::Behind;
use crate::marketplaces::set_auto_update;
use crate::store;

/// Has the plugins looked at, and waits until everything that comes of it is over.
async fn look(alone: &Alone) {
    auto::look(alone.inner(), &mut alone.inner().lock(), Found::default());
    let is_idle = || alone.inner().lock().auto.is_idle();
    alone.until("the end of the look", is_idle).await;
}

#[tokio::test]
async fn nobody_listens() {
    let alone = Alone::start(&["claude"]).await;
    let owed = async || {
        let db = &alone.inner().settings.db;
        db.call(|c| owed(c, "jira")).await.unwrap()
    };
    alone.offer("c1", &[("jira", "1")]).await;
    alone.install("jira").await;
    alone.fake.keep_copies("claude");
    alone.fake.fail("claude", "install_copy", "no");
    alone.offer("c2", &[("jira", "2")]).await;
    assert!(alone.inner().settings.notices.is_closed());
    look(&alone).await;
    assert!(owed().await.is_some());
    alone.fake.mend("claude", "install_copy");
    look(&alone).await;
    assert_eq!(owed().await, None);
    let log = alone.log();
    assert!(log.contains("INFO"), "{log}");
    assert!(!log.contains("ERROR"), "{log}");
    alone.plugins.shutdown().await;
}

const NOW: i64 = 1_800_000_000;
const WORK: &str = "C:\\Users\\a b\\plugins\\work";

fn plugin(name: &str) -> Plugin {
    Plugin {
        name: name.into(),
        marketplace: "01M".into(),
        content: Some("c1".into()),
        is_on: true,
        kept: Kept::default(),
    }
}

fn marketplace() -> Marketplace {
    Marketplace {
        id: "01M".into(),
        name: "qa".into(),
        is_on: true,
        kept: Kept::default(),
    }
}

fn looked(store: Store, behind: &[(&str, &str)]) -> Looked {
    let behind = behind.iter().map(|(agent, why)| Behind {
        agent: agent.to_string(),
        name: agent.to_uppercase(),
        why: why.to_string(),
    });
    Looked {
        plugin: "jira".into(),
        store,
        behind: behind.collect(),
    }
}

fn not_replaced(code: &'static str, message: &str, content: &str) -> Looked {
    let store = Store::NotReplaced {
        why: Failure::new(code, message),
        content: Some(content.into()),
    };
    looked(store, &[])
}

fn cant_install(blocked: Install, id: &str) -> Looked {
    let store = Store::CantInstall {
        blocked,
        extras: vec!["hooks".into()],
        id: id.into(),
    };
    looked(store, &[])
}

/// What the checks found: that this marketplace works, and what failed in it.
fn found(succeeded: bool, failed: &[(Option<&str>, &str)]) -> Found {
    let failed = failed.iter().map(|(plugin, message)| NotChecked {
        marketplace: "01M".into(),
        plugin: plugin.map(str::to_string),
        why: Failure::new("DOWNLOAD_FAILED", message),
    });
    Found {
        succeeded: succeeded.then(|| "01M".to_string()).into_iter().collect(),
        failed: failed.collect(),
    }
}

/// The codes of what is told at `now` of the plugin `jira`, which became `looked`, and of its
/// marketplace.
fn tell(
    now: i64,
    found: &Found,
    looked: Option<Looked>,
    plugin: &mut Plugin,
    marketplace: &mut Marketplace,
) -> Vec<String> {
    let over = Over {
        now,
        work: Path::new(WORK),
        found,
        looked: looked.as_slice(),
    };
    let told = work_out(
        &over,
        std::slice::from_mut(plugin),
        std::slice::from_mut(marketplace),
    );
    let code = |problem: Problem| format!("{} {}", problem.kind, problem.why["code"]);
    told.into_iter().map(|p| code(p).replace('"', "")).collect()
}

/// The id of the only problem.
fn id(looked: Looked) -> String {
    let over = Over {
        now: NOW,
        work: Path::new(WORK),
        found: &Found::default(),
        looked: &[],
    };
    let mut problems = of_update(&over, &plugin("jira"), &looked);
    assert_eq!(problems.len(), 1);
    problems.remove(0).id
}

#[test]
fn the_same_problem() {
    let failed = |message: &str| id(not_replaced("DOWNLOAD_FAILED", message, "c2"));
    let git = "Failed to connect to a.b port 443 after 21034 ms: no";
    assert_eq!(failed(git), failed(&git.replace("21034", "9")));
    assert_ne!(failed(git), failed(&git.replace("connect", "speak")));
    // Git has slashes there, and the Hub what the system has.
    let there = failed(&format!("cannot open '{WORK}\\01KA\\new': no"));
    let slashed = WORK.replace('\\', "/");
    assert_eq!(
        failed(&format!("cannot open '{slashed}/01KBX/new/a.txt': no")),
        there
    );
    assert_ne!(failed("cannot open 'C:/else/new': no"), there);
    assert_ne!(failed(&format!("cannot open '{WORK}\\01KA': yes")), there);
    let twice = |a: &str, b: &str| failed(&format!("{WORK}\\{a} {slashed}/{b}"));
    assert_eq!(twice("x", "y"), twice("z", "w/v"));
    assert_eq!(
        without_what_changes("at 12: no", Path::new(WORK)),
        "at : no"
    );

    // Git's own words, which are cut at another place for each number of digits.
    let official = "https://github.com/anthropics/claude-plugins-official/";
    let after = |ms: &str| {
        format!(
            "fatal: unable to access '{official}': Failed to connect to github.com port 443 after \
             {ms} ms: Could not connect to server"
        )
    };
    let no_host =
        format!("fatal: unable to access '{official}': Could not resolve host: github.com");
    let masked = |text: &str| Failure::new("X", text).message;
    let in_agent = |text: &str| id(looked(Store::Same, &[("a", &masked(text))]));
    let in_check = |text: &str| {
        let over = Over {
            now: NOW,
            work: Path::new(WORK),
            found: &Found::default(),
            looked: &[],
        };
        not_checked(&over, "qa", &Failure::new("DOWNLOAD_FAILED", text)).id
    };
    for digits in 1..=6 {
        let (first, this) = (after("7"), after(&"2".repeat(digits)));
        assert!(masked(&this).ends_with('…'));
        assert_eq!(failed(&this), failed(&first), "{digits}");
        assert_eq!(in_agent(&this), in_agent(&first), "{digits}");
        assert_eq!(in_check(&this), in_check(&first), "{digits}");
    }
    assert_ne!(failed(&no_host), failed(&after("7")));
    assert_ne!(in_agent(&no_host), in_agent(&after("7")));
    assert_ne!(in_check(&no_host), in_check(&after("7")));
    // One that was not cut counts to its end.
    let long = "x".repeat(MESSAGE_CHARS / 8 * 7).replace("xxxx", "xxx ");
    assert_ne!(failed(&format!("{long}a")), failed(&format!("{long}b")));

    assert_ne!(id(not_replaced("IN_USE", git, "c2")), failed(git));
    assert_ne!(id(not_replaced("DOWNLOAD_FAILED", git, "c3")), failed(git));

    let blocked = |blocked, content: &str| id(cant_install(blocked, content));
    assert_eq!(blocked(Install::Extras, "x"), blocked(Install::Extras, "x"));
    assert_ne!(blocked(Install::Extras, "x"), blocked(Install::Extras, "y"));
    assert_ne!(blocked(Install::Extras, "x"), blocked(Install::Empty, "x"));

    let behind = |behind: &[(&str, &str)]| id(looked(Store::Same, behind));
    let both = behind(&[("a1", "no 5"), ("b", "busy")]);
    assert_eq!(behind(&[("b", "busy"), ("a1", "no 17")]), both);
    assert_ne!(behind(&[("a2", "no 5"), ("b", "busy")]), both);
    assert_ne!(behind(&[("a1", "busy"), ("b", "no 5")]), both);
    assert_ne!(behind(&[("a1", "no 5")]), both);
}

#[test]
fn a_day_has_to_pass() {
    const DAY: i64 = 24 * 60 * 60;
    let (mut jira, mut qa) = (plugin("jira"), marketplace());
    let failing = || Some(not_replaced("IN_USE", "x", "c2"));
    let nothing = Found::default();
    let mut at = |now, looked| tell(now, &nothing, looked, &mut jira, &mut qa);
    assert!(at(NOW, failing()).is_empty());
    assert!(at(NOW + DAY - 1, failing()).is_empty());
    assert_eq!(at(NOW + DAY, failing()), ["update IN_USE"]);
    assert!(at(NOW + 2 * DAY, failing()).is_empty());
    assert_eq!(jira.kept.failing_since, Some(NOW));

    // The clock was put back.
    jira.kept = Kept::default();
    let mut at = |now, looked| tell(now, &nothing, looked, &mut jira, &mut qa);
    assert!(at(NOW, failing()).is_empty());
    assert!(at(NOW - DAY, failing()).is_empty());
    assert!(at(NOW - 1, failing()).is_empty());
    assert_eq!(at(NOW, failing()), ["update IN_USE"]);
}

#[test]
fn one_at_a_time() {
    const DAY: i64 = 24 * 60 * 60;
    let (mut jira, mut qa) = (plugin("jira"), marketplace());
    let far = found(true, &[(Some("JIRA"), "gone")]);
    let all = || {
        let mut all = cant_install(Install::Extras, "x");
        all.behind = looked(Store::Same, &[("a", "no")]).behind;
        Some(all)
    };
    let mut at = |now, looked| tell(now, &far, looked, &mut jira, &mut qa);
    assert_eq!(at(NOW, all()), ["update CANT_INSTALL"]);
    assert!(at(NOW + 1, all()).is_empty());
    assert_eq!(at(NOW + DAY, all()), ["update AGENTS_FAILED"]);
    assert_eq!(at(NOW + DAY, all()), ["check DOWNLOAD_FAILED"]);
    assert!(at(NOW + 9 * DAY, all()).is_empty());
    assert_eq!(jira.kept.told.len(), 3);
    // Only what cannot be over by itself is left: what comes after it has a day again.
    let nothing = Found::default();
    let only = Some(cant_install(Install::Extras, "x"));
    assert!(tell(NOW + 9 * DAY, &nothing, only, &mut jira, &mut qa).is_empty());
    assert_eq!((jira.kept.failing_since, jira.kept.told.len()), (None, 3));

    // One that is off only goes with its marketplace.
    let mut jira = Plugin {
        is_on: false,
        ..plugin("jira")
    };
    assert!(tell(NOW, &far, all(), &mut jira, &mut qa).is_empty());
    let told = tell(NOW + DAY, &far, all(), &mut jira, &mut qa);
    assert_eq!(told, ["check DOWNLOAD_FAILED"]);
    qa.is_on = false;
    jira.kept = Kept::default();
    let far = found(false, &[(Some("jira"), "gone"), (None, "gone")]);
    assert!(tell(NOW, &far, all(), &mut jira, &mut qa).is_empty());
    assert_eq!((&jira.kept, &qa.kept), (&Kept::default(), &Kept::default()));
}

#[test]
fn what_is_forgotten_when() {
    let old = || Kept {
        failing_since: Some(NOW - 5),
        told: vec!["x".into()],
    };
    let gone = Kept::default;
    /// What is left of what was kept of the plugin and of its marketplace.
    fn left(
        (is_on, has_marketplace): (bool, bool),
        found: &Found,
        looked: Option<Looked>,
        old: Kept,
    ) -> (Kept, Kept) {
        let (mut jira, mut qa) = (plugin("jira"), marketplace());
        (jira.kept, qa.kept, qa.is_on) = (old.clone(), old, is_on);
        if !has_marketplace {
            jira.marketplace = "gone".into();
        }
        assert!(tell(NOW, found, looked, &mut jira, &mut qa).is_empty());
        (jira.kept, qa.kept)
    }
    let on = (true, true);
    let same = || Some(looked(Store::Same, &[]));
    let unknown = || Some(looked(Store::Unknown, &[]));
    let (works, fails, nothing) = (
        found(true, &[]),
        found(false, &[(None, "x")]),
        Found::default(),
    );

    // The marketplace was checked, and the plugin has no problem.
    assert_eq!(left(on, &works, same(), old()), (gone(), gone()));
    assert_eq!(left(on, &fails, same(), old()), (gone(), old()));
    // Nobody has looked.
    assert_eq!(left(on, &nothing, same(), old()), (old(), old()));
    assert_eq!(left(on, &nothing, None, old()), (old(), old()));
    let other = found(true, &[(Some("wiki"), "x")]);
    assert_eq!(left(on, &other, same(), old()), (gone(), gone()));
    let other = found(false, &[(Some("wiki"), "x")]);
    assert_eq!(left(on, &other, same(), old()), (old(), old()));
    // Nobody checks it.
    assert_eq!(
        left((false, true), &nothing, same(), old()),
        (gone(), old())
    );
    assert_eq!(
        left((true, false), &nothing, same(), old()),
        (gone(), old())
    );
    // A user's job has it.
    assert_eq!(left(on, &works, None, old()), (old(), gone()));
    assert_eq!(left((false, true), &nothing, None, old()), (old(), old()));
    // One that is off is never in the batch.
    let off = |found: &Found| {
        let mut jira = Plugin {
            is_on: false,
            kept: old(),
            ..plugin("jira")
        };
        tell(NOW, found, None, &mut jira, &mut marketplace());
        jira.kept
    };
    assert_eq!([off(&works), off(&fails)], [gone(), gone()]);
    assert_eq!(off(&nothing), old());
    // Not looked into yet.
    assert_eq!(left(on, &works, unknown(), old()), (old(), gone()));

    let since = |failing_since, told: &[&str]| Kept {
        failing_since,
        told: told.iter().map(|id| id.to_string()).collect(),
    };
    let behind = |store| Some(looked(store, &[("a", "no")]));
    let replaced = Some(looked(Store::Replaced, &[]));
    assert_eq!(left(on, &nothing, replaced, old()).0, gone());
    let replaced = left(on, &nothing, behind(Store::Replaced), old()).0;
    assert_eq!(replaced, since(Some(NOW), &[]));
    for store in [Store::Same, Store::Unknown] {
        assert_eq!(left(on, &works, behind(store), old()).0, old());
    }

    // The switches, and removing.
    let dir = tempfile::tempdir().unwrap();
    let c = store::open(dir.path()).unwrap();
    c.execute_batch(
        "INSERT INTO plugin_marketplaces
             (id, name, url, url_key, commit_id, refreshed_at, added_at, failing_since, told)
         VALUES ('01M', 'qa', 'x', 'x', 'c', 1, 1, 7, '[\"x\"]');
         INSERT INTO plugin_auto (plugin, failing_since, told) VALUES ('jira', 7, '[\"x\"]');",
    )
    .unwrap();
    let read = |table: &str| {
        let sql = format!("SELECT failing_since, told FROM {table}");
        let row = c.query_row(&sql, [], |r| kept(r.get(0)?, r.get(1)?));
        row.optional().unwrap()
    };
    let all = || [read("plugin_auto"), read("plugin_marketplaces")];
    let set = |on| {
        let changed = [auto::set(&c, "jira", on), set_auto_update(&c, "01M", on)];
        changed.map(Result::unwrap)
    };
    let kept = || Some(since(Some(7), &["x"]));
    assert_eq!(set(true), [false; 2]);
    assert_eq!(all(), [kept(), kept()]);
    assert_eq!(set(false), [true; 2]);
    assert_eq!(all(), [Some(gone()), Some(gone())]);
    // A plugin that is off can fail in a check of its marketplace, which goes on.
    c.execute_batch("UPDATE plugin_auto SET failing_since = 7, told = '[\"x\"]'")
        .unwrap();
    assert_eq!(set(true), [true; 2]);
    assert_eq!(all(), [kept(), Some(gone())]);
    auto::forget(&c, "jira").unwrap();
    assert_eq!(read("plugin_auto"), None);
}
