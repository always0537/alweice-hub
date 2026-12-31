use std::sync::{Arc, Mutex};

use notify::event::{CreateKind, Flag, ModifyKind, RemoveKind, RenameMode};

use super::*;

#[cfg(windows)]
const BASE: &str = r"C:\w";
#[cfg(not(windows))]
const BASE: &str = "/w";

fn p(rel: &str) -> PathBuf {
    let mut path = PathBuf::from(BASE);
    for part in rel.split('/').filter(|s| !s.is_empty()) {
        path.push(part);
    }
    path
}

fn s(rel: &str) -> String {
    p(rel).to_string_lossy().into_owned()
}

#[derive(Clone, Default)]
struct Fake {
    calls: Arc<Mutex<Vec<String>>>,
    fail: Arc<Mutex<HashSet<PathBuf>>>,
}

impl Fake {
    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }

    fn fail_on(&self, path: PathBuf) {
        self.fail.lock().unwrap().insert(path);
    }
}

impl Backend for Fake {
    fn watch(&mut self, unit: &Unit) -> notify::Result<()> {
        self.calls.lock().unwrap().push(format!(
            "watch {}{}",
            unit.path.display(),
            if unit.recursive { " (recursive)" } else { "" }
        ));
        if self.fail.lock().unwrap().contains(&unit.path) {
            return Err(notify::Error::new(notify::ErrorKind::MaxFilesWatch));
        }
        Ok(())
    }

    fn unwatch(&mut self, path: &Path) -> notify::Result<()> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("unwatch {}", path.display()));
        Err(notify::Error::watch_not_found())
    }
}

fn watches(rule: Rule) -> (Watches, Fake) {
    let fake = Fake::default();
    (Watches::new(rule, Box::new(fake.clone()), None), fake)
}

fn dir(rel: &str) -> Plan {
    Plan {
        shown: s(rel),
        matched: p(rel),
        is_dir: true,
        unit_born: None,
        unit: Some(Unit {
            path: p(rel),
            recursive: false,
        }),
    }
}

fn file(rel: &str) -> Plan {
    let path = p(rel);
    Plan {
        shown: s(rel),
        unit: Some(Unit {
            path: path.parent().unwrap().to_path_buf(),
            recursive: false,
        }),
        matched: path,
        is_dir: false,
        unit_born: None,
    }
}

fn event(kind: EventKind, rels: &[&str]) -> notify::Result<Event> {
    Ok(rels
        .iter()
        .fold(Event::new(kind), |e, rel| e.add_path(p(rel))))
}

fn changed(w: &mut Watches, rels: &[&str]) -> Vec<String> {
    let mut changed = w
        .on_event(event(EventKind::Create(CreateKind::File), rels))
        .changed;
    changed.sort();
    changed
}

const NOW: i64 = 1_000;

#[test]
fn linux_watches_a_folder_itself_and_the_parent_of_anything_else() {
    let exists = |path: &Path| path == p("d");
    let unit = |path: PathBuf| {
        Some(Unit {
            path,
            recursive: false,
        })
    };
    assert_eq!(unit_for(Rule::Linux, &p("d"), true, exists), unit(p("d")));
    assert_eq!(
        unit_for(Rule::Linux, &p("d/f.md"), false, exists),
        unit(p("d"))
    );
    assert_eq!(unit_for(Rule::Linux, &p("d/new/x"), false, exists), None);
}

#[test]
fn two_leases_on_one_folder_watch_it_once() {
    let (mut w, fake) = watches(Rule::Linux);
    let a = w.subscribe(None, vec![dir("d")], NOW).lease;
    let b = w.subscribe(None, vec![file("d/x.md")], NOW).lease;
    assert_ne!(a, b);
    assert_eq!(w.watched_dirs(), 1);
    assert_eq!(fake.calls(), [format!("watch {}", s("d"))]);
    w.subscribe(Some(&a), vec![], NOW);
    assert_eq!(w.watched_dirs(), 1);
    assert!(fake.calls().is_empty());
    w.subscribe(Some(&b), vec![], NOW);
    assert_eq!(w.watched_dirs(), 0);
    assert_eq!(fake.calls(), [format!("unwatch {}", s("d"))]);
}

#[test]
fn a_new_list_replaces_the_old_one() {
    let (mut w, fake) = watches(Rule::Linux);
    let first = w.subscribe(None, vec![dir("d1")], NOW);
    fake.calls();
    let second = w.subscribe(Some(&first.lease), vec![dir("d2")], NOW);
    assert_eq!(second.lease, first.lease);
    assert_eq!(second.watching, [s("d2")]);
    assert_eq!(w.watched_dirs(), 1);
    let calls = fake.calls();
    assert!(calls.contains(&format!("watch {}", s("d2"))), "{calls:?}");
    assert!(calls.contains(&format!("unwatch {}", s("d1"))), "{calls:?}");
}

#[test]
fn a_known_lease_is_kept_and_an_unknown_or_expired_one_is_replaced() {
    let (mut w, _) = watches(Rule::Linux);
    let lease = w.subscribe(None, vec![dir("d")], NOW).lease;
    assert_eq!(
        w.subscribe(Some(&lease), vec![dir("d")], NOW + 30).lease,
        lease
    );
    assert_ne!(w.subscribe(Some("nope"), vec![dir("d")], NOW).lease, "nope");
    let renewed_until = NOW + 30 + LEASE_SECS;
    let fresh = w
        .subscribe(Some(&lease), vec![dir("d")], renewed_until)
        .lease;
    assert_ne!(fresh, lease);
}

#[test]
fn a_lease_not_renewed_in_time_lets_its_folders_go() {
    let (mut w, fake) = watches(Rule::Linux);
    w.subscribe(None, vec![dir("d")], NOW);
    fake.calls();
    w.expire(NOW + LEASE_SECS - 1);
    assert_eq!(w.watched_dirs(), 1);
    w.expire(NOW + LEASE_SECS);
    assert_eq!(w.watched_dirs(), 0);
    assert_eq!(fake.calls(), [format!("unwatch {}", s("d"))]);
}

#[test]
fn a_folder_changes_with_itself_and_its_children_only() {
    let (mut w, _) = watches(Rule::Linux);
    w.subscribe(None, vec![dir("d")], NOW);
    assert_eq!(changed(&mut w, &["d"]), [s("d")]);
    assert_eq!(changed(&mut w, &["d/new.md"]), [s("d")]);
    assert!(changed(&mut w, &["d/sub/deep.md"]).is_empty());
    assert!(changed(&mut w, &["e/x.md"]).is_empty());
}

#[test]
fn a_file_changes_with_itself_only() {
    let (mut w, _) = watches(Rule::Linux);
    w.subscribe(None, vec![file("d/f.md"), file("d/new.md")], NOW);
    assert_eq!(changed(&mut w, &["d/f.md"]), [s("d/f.md")]);
    assert_eq!(changed(&mut w, &["d/new.md"]), [s("d/new.md")]);
    assert!(changed(&mut w, &["d/other.md"]).is_empty());
    assert!(changed(&mut w, &["d"]).is_empty());
}

#[test]
fn one_event_names_each_changed_path_once_across_leases() {
    let (mut w, _) = watches(Rule::Linux);
    w.subscribe(None, vec![dir("d"), file("d/f.md")], NOW);
    w.subscribe(None, vec![dir("d")], NOW);
    assert_eq!(
        changed(&mut w, &["d/f.md", "d/g.md"]),
        [s("d"), s("d/f.md")]
    );
}

#[test]
fn a_path_that_cannot_be_watched_goes_to_fallback() {
    let (mut w, fake) = watches(Rule::Linux);
    fake.fail_on(p("full"));
    let mut nowhere = file("no/such/x");
    nowhere.unit = None;
    let answer = w.subscribe(None, vec![dir("d"), dir("full"), nowhere], NOW);
    assert_eq!(answer.watching, [s("d")]);
    assert_eq!(answer.fallback, [s("full"), s("no/such/x")]);
    assert_eq!(w.watched_dirs(), 1);
    assert!(changed(&mut w, &["full/x"]).is_empty());
}

#[test]
fn the_same_path_twice_is_one_path() {
    let (mut w, _) = watches(Rule::Linux);
    let answer = w.subscribe(None, vec![dir("d"), dir("d")], NOW);
    assert_eq!(answer.watching, [s("d")]);
}

#[test]
fn lost_events_or_a_broken_watch_change_every_watched_path() {
    let (mut w, fake) = watches(Rule::Linux);
    fake.fail_on(p("full"));
    w.subscribe(None, vec![dir("d"), file("e/f.md")], NOW);
    w.subscribe(None, vec![dir("full")], NOW);
    let everything = vec![s("d"), s("e/f.md")];
    let rescan = Event::new(EventKind::Other).set_flag(Flag::Rescan);
    let mut seen = w.on_event(Ok(rescan)).changed;
    seen.sort();
    assert_eq!(seen, everything);
    let mut seen = w
        .on_event(Err(notify::Error::generic("watch broke")))
        .changed;
    seen.sort();
    assert_eq!(seen, everything);
}

#[test]
fn a_watched_folder_removed_is_planned_again_and_watched_anew() {
    let (mut w, fake) = watches(Rule::Linux);
    w.subscribe(None, vec![dir("d/sub")], NOW);
    fake.calls();
    let seen = w.on_event(event(EventKind::Remove(RemoveKind::Folder), &["d/sub"]));
    assert!(seen.replan);
    assert_eq!(seen.changed, [s("d/sub")]);
    assert_eq!(w.planned_paths(), [p("d/sub")]);
    w.replan(vec![file("d/sub")]);
    assert_eq!(
        fake.calls(),
        [
            format!("unwatch {}", s("d/sub")),
            format!("watch {}", s("d"))
        ]
    );
    assert_eq!(changed(&mut w, &["d/sub"]), [s("d/sub")]);
}

#[test]
fn a_new_folder_where_the_watched_one_was_renamed_away_is_watched_on_renewal() {
    let born = |secs: u64| {
        let mut plan = dir("d");
        plan.unit_born = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs));
        plan
    };
    let (mut w, fake) = watches(Rule::Linux);
    let a = w.subscribe(None, vec![born(1)], NOW).lease;
    let b = w.subscribe(None, vec![born(1)], NOW).lease;
    fake.calls();
    w.subscribe(Some(&a), vec![born(1)], NOW + 30);
    assert!(fake.calls().is_empty());
    w.subscribe(Some(&a), vec![born(2)], NOW + 30);
    assert_eq!(fake.calls(), [format!("watch {}", s("d"))]);
    w.subscribe(Some(&b), vec![born(1)], NOW + 30);
    w.subscribe(Some(&a), vec![born(2)], NOW + 30);
    assert!(fake.calls().is_empty());
    assert_eq!(w.watched_dirs(), 1);
}

#[test]
fn a_watched_folder_back_under_the_same_name_is_watched_again() {
    let (mut w, fake) = watches(Rule::Linux);
    w.subscribe(None, vec![dir("d")], NOW);
    fake.calls();
    let rename = EventKind::Modify(ModifyKind::Name(RenameMode::From));
    assert!(w.on_event(event(rename, &["d"])).replan);
    w.replan(vec![dir("d")]);
    assert_eq!(fake.calls(), [format!("watch {}", s("d"))]);
    assert_eq!(w.watched_dirs(), 1);
}

#[test]
fn changes_inside_a_watched_folder_need_no_new_plan() {
    let (mut w, _) = watches(Rule::Linux);
    w.subscribe(None, vec![dir("d")], NOW);
    assert!(
        !w.on_event(event(EventKind::Remove(RemoveKind::File), &["d/x"]))
            .replan
    );
    assert!(
        !w.on_event(event(EventKind::Create(CreateKind::Folder), &["d/x"]))
            .replan
    );
}

fn at(base: Instant, ms: u64) -> Instant {
    base + Duration::from_millis(ms)
}

#[test]
fn changes_close_together_go_out_once_after_a_quiet_moment() {
    let base = Instant::now();
    let mut d = Debounce::default();
    assert_eq!(d.due(), None);
    for (i, name) in ["a", "b", "a", "c", "d"].iter().enumerate() {
        d.add(vec![name.to_string()], at(base, i as u64 * 10));
    }
    assert_eq!(d.due(), Some(at(base, 40 + 200)));
    assert_eq!(d.take(at(base, 239)), None);
    assert_eq!(
        d.take(at(base, 240)),
        Some(vec!["a".into(), "b".into(), "c".into(), "d".into()])
    );
    assert_eq!(d.due(), None);
    assert_eq!(d.take(at(base, 10_000)), None);
}

#[test]
fn changes_without_pause_still_go_out_after_a_second() {
    let base = Instant::now();
    let mut d = Debounce::default();
    let mut out = Vec::new();
    for ms in (0..1_500).step_by(100) {
        if let Some(paths) = d.take(at(base, ms)) {
            out.push((ms, paths));
        }
        d.add(vec![format!("p{ms}")], at(base, ms));
    }
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(out[0].0, 1_000);
    assert_eq!(out[0].1.len(), 10);
}

#[test]
fn nothing_changed_starts_no_wait() {
    let mut d = Debounce::default();
    d.add(vec![], Instant::now());
    assert_eq!(d.due(), None);
}

#[cfg(windows)]
mod windows {
    use super::*;

    fn pb(raw: &str) -> PathBuf {
        PathBuf::from(raw)
    }

    fn unit(raw: &str, recursive: bool) -> Option<Unit> {
        Some(Unit {
            path: pb(raw),
            recursive,
        })
    }

    fn win_unit(raw: &str, exists: &[&str]) -> Option<Unit> {
        let exists: Vec<PathBuf> = exists.iter().map(|e| pb(e)).collect();
        unit_for(Rule::Windows, &pb(raw), false, |path| {
            exists.iter().any(|e| e == path)
        })
    }

    #[test]
    fn the_unit_is_the_first_folder_below_the_root() {
        assert_eq!(win_unit(r"C:\a\b\c", &[r"C:\a"]), unit(r"C:\a", true));
        assert_eq!(win_unit(r"C:\a", &[r"C:\a"]), unit(r"C:\a", true));
        assert_eq!(win_unit(r"C:\", &[]), unit(r"C:\", false));
        assert_eq!(win_unit(r"C:\x.txt", &[]), unit(r"C:\", false));
        assert_eq!(win_unit(r"C:\a\new\x", &[r"C:\a"]), unit(r"C:\a", true));
        assert_eq!(win_unit(r"C:\gone\x", &[]), unit(r"C:\", false));
        assert_eq!(
            win_unit(r"\\srv\share\a\b", &[r"\\srv\share\a"]),
            unit(r"\\srv\share\a", true)
        );
    }

    #[test]
    fn a_verbatim_path_is_normalized_before_the_unit_is_picked() {
        let matched = resolved(&pb(r"C:\a\b"), |_| Ok(pb(r"\\?\C:\a\b")));
        assert_eq!(matched, pb(r"C:\a\b"));
        assert_eq!(
            win_unit(&matched.to_string_lossy(), &[r"C:\a"]),
            unit(r"C:\a", true)
        );
    }

    #[test]
    fn the_missing_end_of_a_path_is_kept_after_the_part_that_exists() {
        let canonical = |path: &Path| {
            if path == Path::new(r"C:\a") {
                Ok(pb(r"\\?\C:\A"))
            } else {
                Err(io::Error::from(io::ErrorKind::NotFound))
            }
        };
        assert_eq!(resolved(&pb(r"C:\a\new\x"), canonical), pb(r"C:\A\new\x"));
    }

    #[test]
    fn a_junction_is_compared_by_where_it_leads() {
        let canonical = |path: &Path| {
            if path == Path::new(r"C:\t\link\sub") {
                Ok(pb(r"\\?\C:\t\target\sub"))
            } else {
                Err(io::Error::from(io::ErrorKind::NotFound))
            }
        };
        assert_eq!(
            resolved(&pb(r"C:\t\link\sub"), canonical),
            pb(r"C:\t\target\sub")
        );
    }

    fn win_dir(shown: &str, matched: &str, top: &str) -> Plan {
        Plan {
            shown: shown.into(),
            matched: pb(matched),
            is_dir: true,
            unit_born: None,
            unit: unit(top, true),
        }
    }

    fn win_changed(w: &mut Watches, path: &str) -> Vec<String> {
        let e = Event::new(EventKind::Create(CreateKind::File)).add_path(pb(path));
        w.on_event(Ok(e)).changed
    }

    #[test]
    fn only_events_about_a_watched_path_count() {
        let (mut w, _) = watches(Rule::Windows);
        w.subscribe(None, vec![win_dir(r"C:\a\b", r"C:\a\b", r"C:\a")], NOW);
        assert!(win_changed(&mut w, r"C:\a\e\f.txt").is_empty());
        assert!(win_changed(&mut w, r"C:\a\b\sub\deep\f.txt").is_empty());
        assert_eq!(win_changed(&mut w, r"C:\a\b\f.txt"), [r"C:\a\b"]);
        assert_eq!(win_changed(&mut w, r"C:\A\B\G.TXT"), [r"C:\a\b"]);
    }

    #[test]
    fn events_are_reported_in_the_spelling_asked_for() {
        let (mut w, _) = watches(Rule::Windows);
        let plan = win_dir(r"C:\t\link\sub", r"C:\t\target\sub", r"C:\t");
        w.subscribe(None, vec![plan], NOW);
        assert_eq!(
            win_changed(&mut w, r"C:\t\target\sub\new.txt"),
            [r"C:\t\link\sub"]
        );
    }

    #[test]
    fn a_first_level_folder_renamed_or_removed_needs_a_new_plan() {
        let (mut w, fake) = watches(Rule::Windows);
        w.subscribe(None, vec![win_dir(r"C:\a\b", r"C:\a\b", r"C:\a")], NOW);
        fake.calls();
        let rename = EventKind::Modify(ModifyKind::Name(RenameMode::From));
        let e = Event::new(rename).add_path(pb(r"C:\a"));
        assert!(w.on_event(Ok(e)).replan);
        let gone = Plan {
            shown: r"C:\a\b".into(),
            matched: pb(r"C:\a\b"),
            is_dir: false,
            unit_born: None,
            unit: unit(r"C:\", false),
        };
        w.replan(vec![gone]);
        assert_eq!(fake.calls(), [r"unwatch C:\a", r"watch C:\"]);
        let e = Event::new(EventKind::Create(CreateKind::Folder)).add_path(pb(r"C:\a"));
        assert!(w.on_event(Ok(e)).replan);
        let e = Event::new(EventKind::Create(CreateKind::File)).add_path(pb(r"C:\a\x"));
        assert!(!w.on_event(Ok(e)).replan);
    }
}

mod on_this_system {
    use std::fs;

    use notify::event::{DataChange, ModifyKind};

    use super::*;

    struct OnDisk {
        dir: tempfile::TempDir,
        watches: Watches,
        lease: Option<String>,
    }

    fn on_disk() -> OnDisk {
        OnDisk {
            dir: tempfile::tempdir().unwrap(),
            watches: watches(Rule::of_host()).0,
            lease: None,
        }
    }

    impl OnDisk {
        fn at(&self, name: &str) -> PathBuf {
            self.dir.path().join(name)
        }

        fn watch(&mut self, path: &Path) {
            let plans = vec![plan(self.watches.rule(), path)];
            let told = self.watches.subscribe(self.lease.as_deref(), plans, NOW);
            assert_eq!(told.watching, [path.to_string_lossy()]);
            self.lease = Some(told.lease);
        }

        fn changed(&mut self, kind: EventKind, paths: &[&Path]) -> Vec<PathBuf> {
            let event = paths
                .iter()
                .fold(Event::new(kind), |event, path| event.add_path(path.into()));
            let event = long_names(self.watches.rule(), event);
            let changed = self.watches.on_event(Ok(event)).changed;
            changed.into_iter().map(PathBuf::from).collect()
        }
    }

    const WRITTEN: EventKind = EventKind::Modify(ModifyKind::Data(DataChange::Any));
    const MADE: EventKind = EventKind::Create(CreateKind::Any);

    #[test]
    fn a_watched_file_rewritten_changes_it() {
        let mut d = on_disk();
        let (file, other) = (d.at("f.md"), d.at("other.md"));
        fs::write(&file, "one").unwrap();
        fs::write(&other, "one").unwrap();
        d.watch(&file);
        assert!(d.changed(WRITTEN, &[&other]).is_empty());
        assert_eq!(d.changed(WRITTEN, &[&file]), [file]);
    }

    #[test]
    fn a_missing_path_is_watched_and_changes_when_it_appears() {
        let mut d = on_disk();
        let new = d.at("new.md");
        d.watch(&new);
        fs::write(&new, "x").unwrap();
        assert_eq!(d.changed(MADE, &[&new]), [new]);
    }

    #[test]
    fn a_file_removed_and_renamed_over_changes() {
        let mut d = on_disk();
        let (file, part) = (d.at("f.md"), d.at("f.md.tmp"));
        fs::write(&file, "one").unwrap();
        fs::write(&part, "two").unwrap();
        d.watch(&file);
        fs::remove_file(&file).unwrap();
        let removed = EventKind::Remove(RemoveKind::Any);
        assert_eq!(d.changed(removed, &[&file]), [&*file]);
        fs::rename(&part, &file).unwrap();
        let renamed = |mode| EventKind::Modify(ModifyKind::Name(mode));
        assert!(d.changed(renamed(RenameMode::From), &[&part]).is_empty());
        assert_eq!(d.changed(renamed(RenameMode::To), &[&file]), [&*file]);
        let both = renamed(RenameMode::Both);
        assert_eq!(d.changed(both, &[&part, &file]), [&*file]);
    }

    #[test]
    fn a_folder_that_appears_is_watched_itself_after_the_renewal() {
        let mut d = on_disk();
        let sub = d.at("sub");
        let inside = sub.join("x.md");
        d.watch(&sub);
        fs::create_dir(&sub).unwrap();
        assert_eq!(d.changed(MADE, &[&sub]), [&*sub]);
        assert!(d.changed(MADE, &[&inside]).is_empty());
        d.watch(&sub);
        assert_eq!(d.changed(MADE, &[&inside]), [&*sub]);
    }

    /// `None` when the volume makes no 8.3 names.
    #[cfg(windows)]
    fn short_path(path: &Path) -> Option<PathBuf> {
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("cmd")
            .raw_arg(format!(
                r#"/c for %I in ("{}") do @echo %~sI"#,
                path.display()
            ))
            .output()
            .unwrap();
        let short = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        (out.status.success() && short != path && short.exists()).then_some(short)
    }

    #[cfg(windows)]
    #[test]
    fn a_change_made_through_a_short_name_is_heard() {
        let mut d = on_disk();
        let folder = d.at("a folder with a long name");
        fs::create_dir(&folder).unwrap();
        let Some(short) = short_path(&folder) else {
            eprintln!("skipped: no 8.3 name for {}", folder.display());
            return;
        };
        d.watch(&folder);
        let new = short.join("new.md");
        fs::write(&new, "x").unwrap();
        assert_eq!(d.changed(MADE, &[&new]), [folder]);
    }
}
