use std::fs;

use super::*;

const OS: Os = if cfg!(windows) {
    Os::Windows
} else {
    Os::Linux
};

/// `<t>/home/wc` (home) holding `.alweice-hub` (the data folder, with `hub.db` and `sub`) and
/// `proj`; `<t>/d/.alweice-trash-x/files/01X` (a trash folder).
fn layout() -> (tempfile::TempDir, Protected) {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home/wc");
    let hub = home.join(".alweice-hub");
    fs::create_dir_all(hub.join("sub")).unwrap();
    fs::write(hub.join("hub.db"), b"").unwrap();
    fs::create_dir_all(home.join("proj")).unwrap();
    let trash = t.path().join("d/.alweice-trash-x");
    fs::create_dir_all(trash.join("files/01X")).unwrap();
    let p = Protected::new(OS, &hub, Some(&home), &[trash]);
    (t, p)
}

#[test]
fn item_locks() {
    let (t, p) = layout();
    let at = |rel: &str| t.path().join(rel);
    assert_eq!(p.item_lock(&at("home/wc")), Some(Lock::Root));
    assert_eq!(p.item_lock(&at("home")), Some(Lock::Hub));
    assert_eq!(p.item_lock(&at("home/wc/.alweice-hub")), Some(Lock::Hub));
    assert_eq!(
        p.item_lock(&at("home/wc/.alweice-hub/hub.db")),
        Some(Lock::Hub)
    );
    assert_eq!(p.item_lock(&at("home/wc/proj")), None);
    assert_eq!(p.item_lock(&at("d/.alweice-trash-x")), Some(Lock::Trash));
    assert_eq!(
        p.item_lock(&at("d/.alweice-trash-x/files/01X")),
        Some(Lock::Trash)
    );
    assert_eq!(p.item_lock(&at("d")), None);
    let root = if cfg!(windows) {
        Path::new("C:\\")
    } else {
        Path::new("/")
    };
    assert_eq!(p.item_lock(root), Some(Lock::Root));
}

#[test]
fn a_name_that_only_starts_the_same_is_not_inside() {
    let (t, p) = layout();
    let near = t.path().join("home/wc/.alweice-hub2");
    fs::create_dir(&near).unwrap();
    assert_eq!(p.item_lock(&near), None);
    assert!(!p.inside_lock(&near));
}

#[test]
fn inside_locks() {
    let (t, p) = layout();
    let at = |rel: &str| t.path().join(rel);
    assert!(!p.inside_lock(&at("home/wc")));
    assert!(!p.inside_lock(&at("home")));
    assert!(!p.inside_lock(&at("home/wc/proj")));
    assert_eq!(
        p.inside_lock_kind(&at("home/wc/.alweice-hub")),
        Some(Lock::Hub)
    );
    assert!(p.inside_lock(&at("home/wc/.alweice-hub/sub")));
    assert_eq!(
        p.inside_lock_kind(&at("d/.alweice-trash-x")),
        Some(Lock::Trash)
    );
    assert!(p.inside_lock(&at("home/wc/.alweice-hub/new/deeper")));
    assert!(!p.inside_lock(&at("home/wc/new/deeper")));
}

#[test]
fn lock_words() {
    assert_eq!(serde_json::to_value(Lock::Hub).unwrap(), "hub");
    assert_eq!(serde_json::to_value(Lock::Trash).unwrap(), "trash");
    assert_eq!(serde_json::to_value(Lock::Root).unwrap(), "root");
    let e = path_locked(Lock::Trash);
    assert_eq!((e.status, e.code), (StatusCode::FORBIDDEN, "PATH_LOCKED"));
    assert_eq!(e.message, "Use Recently deleted to manage the trash.");
    assert_eq!(Lock::Hub.message(), "Hub needs this folder.");
    assert_eq!(
        Lock::Root.message(),
        "Drives and your home folder can't be changed."
    );
}

#[test]
fn trash_roots_are_read_from_the_table() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(include_str!(
        "../../../../../hub-base/migrations/0016_trash_roots.sql"
    ))
    .unwrap();
    assert!(trash_roots(&conn).unwrap().is_empty());
    conn.execute("INSERT INTO trash_roots (root) VALUES ('/b'), ('/a')", [])
        .unwrap();
    assert_eq!(
        trash_roots(&conn).unwrap(),
        vec![PathBuf::from("/a"), PathBuf::from("/b")]
    );
}

#[cfg(unix)]
#[test]
fn a_link_to_the_data_folder_can_go_but_takes_nothing_in() {
    let (t, p) = layout();
    let link = t.path().join("home/wc/link");
    std::os::unix::fs::symlink(t.path().join("home/wc/.alweice-hub"), &link).unwrap();
    assert_eq!(p.item_lock(&link), None);
    assert!(p.inside_lock(&link));
}

#[cfg(windows)]
#[test]
fn windows_ignores_case() {
    let (t, p) = layout();
    let upper = t.path().join("HOME/WC/.ALWEICE-HUB");
    assert_eq!(p.item_lock(&upper), Some(Lock::Hub));
    assert!(p.inside_lock(&upper.join("SUB")));
}
