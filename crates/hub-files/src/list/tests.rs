use super::*;
use crate::rig::{Answer, Rig, browser, query, text};

fn asked(offset: Option<&str>, limit: Option<&str>) -> (u64, u64) {
    let query = ListQuery {
        path: None,
        offset: offset.map(str::to_string),
        limit: limit.map(str::to_string),
    };
    asked_page(&query).unwrap()
}

fn files(count: usize) -> Vec<Entry> {
    let mut entries: Vec<Entry> = (0..count)
        .rev()
        .map(|i| Entry {
            name: format!("f{i}"),
            kind: Kind::File,
            hidden: false,
        })
        .collect();
    entries.sort_by(order);
    entries
}

fn names(entries: &[Entry]) -> Vec<&str> {
    entries.iter().map(|e| e.name.as_str()).collect()
}

fn entry<'a>(listing: &'a Listing, name: &str) -> &'a Entry {
    let mut entries = listing.entries.iter();
    entries.find(|e| e.name == name).unwrap()
}

async fn answer(rig: &Rig, pairs: &[(&str, &str)]) -> serde_json::Value {
    let listed = list(rig.state(), browser(), HeaderMap::new(), query(pairs)).await;
    Answer::of(listed).await.json()
}

#[test]
fn a_big_folder_comes_in_pages() {
    let all = files(2500);
    let page = |offset, limit| {
        let (offset, limit) = asked(offset, limit);
        names(page_of(&all, offset, limit))
    };
    let (first, second) = (page(None, None), page(Some("2000"), None));
    assert_eq!((first.len(), second.len()), (2000, 500));
    let want: Vec<String> = (0..2500).map(|i| format!("f{i}")).collect();
    assert_eq!([first, second].concat(), want);
    assert_eq!(page(Some("10"), Some("3")), ["f10", "f11", "f12"]);
    assert!(page(Some("3000"), None).is_empty());
}

#[test]
fn a_page_holds_at_most_5000() {
    let (offset, limit) = asked(None, Some("6000"));
    assert_eq!(page_of(&files(5001), offset, limit).len(), 5000);
}

#[tokio::test]
async fn a_page_tells_where_it_is_in_the_whole_folder() {
    let rig = Rig::new();
    let dir = text(&rig.folder("d"));
    for i in 0..5 {
        rig.file(&format!("d/f{i}"), b"");
    }
    let page = answer(&rig, &[("path", &dir), ("offset", "1"), ("limit", "3")]).await;
    let shown: Vec<&str> = (page["entries"].as_array().unwrap().iter())
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(shown, ["f1", "f2", "f3"]);
    assert_eq!((&page["total"], &page["offset"]), (&json!(5), &json!(1)));
    let past = answer(&rig, &[("path", &dir), ("offset", "9")]).await;
    assert_eq!((&past["total"], &past["entries"]), (&json!(5), &json!([])));
    assert_eq!(past["mtime"], page["mtime"]);
}

#[tokio::test]
async fn the_home_folder_and_a_root() {
    let rig = Rig::new();
    let home = answer(&rig, &[("path", "~")]).await;
    assert_eq!(home["path"], rig.normalized(&rig.home()));
    let root = text(&hub_platform::fs_roots()[0]);
    let listed = answer(&rig, &[("path", &root), ("limit", "1")]).await;
    assert_eq!(listed["path"], root);
    assert_eq!(listed["parent"], serde_json::Value::Null);
}

#[test]
fn names_with_a_leading_dot_are_hidden() {
    let dir = tempfile::tempdir().unwrap();
    for name in [".env", "plain.txt"] {
        fs::write(dir.path().join(name), b"x").unwrap();
    }
    for name in [".git", "src"] {
        fs::create_dir(dir.path().join(name)).unwrap();
    }
    let listing = list_entries(dir.path()).unwrap();
    for (name, hidden) in [
        (".env", true),
        (".git", true),
        ("plain.txt", false),
        ("src", false),
    ] {
        assert_eq!(entry(&listing, name).hidden, hidden, "{name}");
    }
}

#[cfg(windows)]
#[test]
fn the_windows_hidden_attribute_hides_an_item() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["secret.txt", "open.txt"] {
        fs::write(dir.path().join(name), b"x").unwrap();
    }
    let status = std::process::Command::new("attrib")
        .arg("+h")
        .arg(dir.path().join("secret.txt"))
        .status()
        .unwrap();
    assert!(status.success());
    let listing = list_entries(dir.path()).unwrap();
    assert!(entry(&listing, "secret.txt").hidden);
    assert!(!entry(&listing, "open.txt").hidden);
}

#[cfg(unix)]
#[test]
fn a_link_is_the_kind_it_points_to() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    fs::create_dir(at("real")).unwrap();
    std::os::unix::fs::symlink(at("real"), at("to-dir")).unwrap();
    std::os::unix::fs::symlink(at("nothing"), at("broken")).unwrap();
    let listing = list_entries(dir.path()).unwrap();
    assert_eq!(entry(&listing, "to-dir").kind, Kind::Dir);
    assert_eq!(entry(&listing, "broken").kind, Kind::File);
}

#[cfg(unix)]
#[test]
fn a_folder_nobody_may_open_is_unreadable() {
    let dir = tempfile::tempdir().unwrap();
    hub_platform::set_unix_mode(dir.path(), 0o000).unwrap();
    let listed = list_entries(dir.path());
    hub_platform::set_unix_mode(dir.path(), 0o755).unwrap();
    let e = listed.unwrap_err().into_api();
    assert_eq!((e.status.as_u16(), e.code), (400, "DIR_UNREADABLE"));
}

#[test]
fn the_files_of_a_save_are_not_listed() {
    let dir = tempfile::tempdir().unwrap();
    let id = "0123456789abcdef0123456789abcdef";
    let mut want = [
        "a.txt".to_string(),
        format!("a.txt.alweice-edit-{id}"),
        format!(".a.txt.alweice-edit-{}", &id[1..]),
        format!(".a.txt.alweice-edit-{id}0"),
        format!(".a.txt.alweice-edit-{}g", &id[1..]),
        format!("a.txt.alweice-backup-{id}"),
    ];
    let left_out = format!(".a.txt.alweice-edit-{id}");
    for name in want.iter().chain([&left_out]) {
        fs::write(dir.path().join(name), b"x").unwrap();
    }
    let listing = list_entries(dir.path()).unwrap();
    let mut shown = names(&listing.entries);
    shown.sort_unstable();
    want.sort();
    assert_eq!(shown, want);
}
