use super::*;
use crate::rig::{Rig, body, browser, names_in, text};

async fn renamed(rig: &Rig, path: &Path, name: &str) -> Result<PathBuf, ApiError> {
    let asked = body(&json!({"path": text(path), "name": name}));
    let auth = browser();
    run(&rig.state, auth.as_deref(), &HeaderMap::new(), asked).await
}

async fn refused(rig: &Rig, path: &Path, name: &str) -> (u16, &'static str, String) {
    let e = renamed(rig, path, name).await.unwrap_err();
    (e.status.as_u16(), e.code, e.message)
}

#[tokio::test]
async fn a_name_already_there_is_never_replaced() {
    let rig = Rig::new();
    let (a, b) = (rig.file("proj/a.txt", b"a"), rig.file("proj/b.txt", b"b"));
    let (status, code, _) = refused(&rig, &a, "b.txt").await;
    assert_eq!((status, code), (409, "NAME_TAKEN"));
    assert_eq!(fs::read(&a).unwrap(), b"a");
    assert_eq!(fs::read(&b).unwrap(), b"b");
}

#[tokio::test]
async fn a_bad_name_or_an_item_that_is_gone() {
    let rig = Rig::new();
    let a = rig.file("proj/a.txt", b"a");
    let (status, code, _) = refused(&rig, &a, "").await;
    assert_eq!((status, code), (400, "NAME_EMPTY"));
    let (status, code, message) = refused(&rig, &a, "x/y").await;
    assert_eq!((status, code), (400, "NAME_INVALID"));
    assert!(message.contains('/'), "{message}");
    let gone = a.with_file_name("gone.txt");
    let (status, code, _) = refused(&rig, &gone, "x").await;
    assert_eq!((status, code), (404, "ITEM_GONE"));
    assert_eq!(names_in(a.parent().unwrap()), ["a.txt"]);
}

#[tokio::test]
async fn home_and_what_hub_needs_keep_their_names() {
    let rig = Rig::new();
    let of_home = "Drives and your home folder can't be changed.";
    let of_hub = "Hub needs this folder.";
    let db = rig.data_dir().join("hub.db");
    assert!(db.is_file());
    for (path, message) in [
        (&*rig.home(), of_home),
        (&db, of_hub),
        (rig.tmp.path(), of_hub),
    ] {
        let expected = (403, "PATH_LOCKED", message.to_string());
        assert_eq!(refused(&rig, path, "moved").await, expected, "{path:?}");
        assert!(path.exists(), "{path:?}");
    }
}

#[cfg(windows)]
#[tokio::test]
async fn a_change_of_case_only() {
    let rig = Rig::new();
    let readme = rig.file("proj/readme.md", b"text");
    renamed(&rig, &readme, "README.md").await.unwrap();
    let proj = readme.parent().unwrap();
    assert_eq!(names_in(proj), ["README.md"]);
    assert_eq!(fs::read(proj.join("README.md")).unwrap(), b"text");
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_is_renamed_not_its_target() {
    let rig = Rig::new();
    let target = rig.folder("proj/target");
    let link = target.with_file_name("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let to = renamed(&rig, &link, "renamed").await.unwrap();
    assert!(fs::symlink_metadata(&to).unwrap().is_symlink());
    assert_eq!(names_in(link.parent().unwrap()), ["renamed", "target"]);
}
