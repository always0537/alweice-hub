use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use tokio::io::ReadBuf;
use tokio::sync::Notify;

use super::*;

fn part_files(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".alweice-part-"))
        .collect()
}

#[test]
fn place_renames_when_the_name_is_free() {
    let t = tempfile::tempdir().unwrap();
    let (from, to) = (t.path().join("a"), t.path().join("b"));
    fs::write(&from, b"a").unwrap();
    place_no_replace(&from, &to).unwrap();
    assert!(!from.exists());
    assert_eq!(fs::read(&to).unwrap(), b"a");
}

#[test]
fn place_leaves_a_taken_name_alone() {
    let t = tempfile::tempdir().unwrap();
    let from = t.path().join("a");
    fs::write(&from, b"a").unwrap();
    let file = t.path().join("file");
    fs::write(&file, b"file").unwrap();
    let dir = t.path().join("dir");
    fs::create_dir(&dir).unwrap();
    for to in [&file, &dir] {
        assert!(matches!(
            place_no_replace(&from, to),
            Err(PlaceError::Exists)
        ));
    }
    assert_eq!(fs::read(&from).unwrap(), b"a");
    assert_eq!(fs::read(&file).unwrap(), b"file");
    assert!(dir.is_dir());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
}

fn mib_with_nuls() -> Vec<u8> {
    (0..1024 * 1024).map(|i| (i % 251) as u8).collect()
}

#[tokio::test]
async fn writes_then_places() {
    let t = tempfile::tempdir().unwrap();
    let bytes = mib_with_nuls();
    let dest = t.path().join("big.bin");
    let placed = write_part_then_place(&dest, &bytes[..], Some(bytes.len() as u64), OnExists::Fail)
        .await
        .unwrap();
    assert_eq!(placed, dest);
    assert_eq!(fs::read(&dest).unwrap(), bytes);
    assert!(part_files(t.path()).is_empty());
}

#[tokio::test]
async fn a_body_of_the_wrong_size_leaves_nothing() {
    let t = tempfile::tempdir().unwrap();
    let dest = t.path().join("x.txt");
    for (body, expected) in [(&b"abcd"[..], 5), (&b"abcdef"[..], 5)] {
        let e = write_part_then_place(&dest, body, Some(expected), OnExists::Fail)
            .await
            .unwrap_err();
        assert!(e.is_size_mismatch(), "{e:?}");
        assert_eq!(e.code_str(), "FAILED");
        assert!(!dest.exists());
        assert!(part_files(t.path()).is_empty());
    }
}

/// Gives `head`, then either an error or nothing ever again; `parked` hears when it starts
/// giving nothing.
struct Body {
    head: Option<Vec<u8>>,
    then_fail: bool,
    parked: Option<Arc<Notify>>,
}

impl AsyncRead for Body {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if let Some(head) = self.head.take() {
            buf.put_slice(&head);
            return Poll::Ready(Ok(()));
        }
        if self.then_fail {
            return Poll::Ready(Err(io::Error::other("the connection broke")));
        }
        if let Some(parked) = &self.parked {
            parked.notify_one();
        }
        Poll::Pending
    }
}

#[tokio::test]
async fn a_read_error_leaves_nothing() {
    let t = tempfile::tempdir().unwrap();
    let dest = t.path().join("x.txt");
    let body = Body {
        head: Some(vec![7; 1000]),
        then_fail: true,
        parked: None,
    };
    let e = write_part_then_place(&dest, body, Some(2000), OnExists::Fail)
        .await
        .unwrap_err();
    assert_eq!(e.code_str(), "FAILED");
    assert!(e.message.contains("the connection broke"), "{e:?}");
    assert!(!dest.exists());
    assert!(part_files(t.path()).is_empty());
}

#[tokio::test]
async fn a_dropped_write_leaves_nothing() {
    let t = tempfile::tempdir().unwrap();
    let dest = t.path().join("x.txt");
    let parked = Arc::new(Notify::new());
    let body = Body {
        head: Some(vec![7; 1000]),
        then_fail: false,
        parked: Some(parked.clone()),
    };
    let mut write = Box::pin(write_part_then_place(&dest, body, None, OnExists::Fail));
    // Driven until the body has nothing more to give: the part file is written by then.
    tokio::select! {
        done = &mut write => panic!("the write ended: {done:?}"),
        () = parked.notified() => {}
    }
    assert_eq!(part_files(t.path()).len(), 1);
    drop(write);
    assert!(!dest.exists());
    assert!(part_files(t.path()).is_empty());
}

#[tokio::test]
async fn a_taken_name_fails_or_keeps_both() {
    let t = tempfile::tempdir().unwrap();
    let dest = t.path().join("x.txt");
    fs::write(&dest, b"old").unwrap();
    let e = write_part_then_place(&dest, &b"new"[..], None, OnExists::Fail)
        .await
        .unwrap_err();
    assert_eq!(e.code_str(), "SKIPPED_NEW_CONFLICT");
    assert_eq!(fs::read(&dest).unwrap(), b"old");
    assert!(part_files(t.path()).is_empty());

    let first = write_part_then_place(&dest, &b"one"[..], None, OnExists::KeepBoth)
        .await
        .unwrap();
    assert_eq!(first, t.path().join("x (1).txt"));
    let second = write_part_then_place(&dest, &b"two"[..], None, OnExists::KeepBoth)
        .await
        .unwrap();
    assert_eq!(second, t.path().join("x (2).txt"));
    assert_eq!(fs::read(&dest).unwrap(), b"old");
    assert_eq!(fs::read(&first).unwrap(), b"one");
    assert_eq!(fs::read(&second).unwrap(), b"two");
}

/// Moves what it replaces into `aside`, or fails when `fail` is set.
struct Aside {
    aside: PathBuf,
    fail: bool,
    calls: Mutex<Vec<PathBuf>>,
}

#[async_trait::async_trait]
impl Replacer for Aside {
    async fn replace_out(&self, path: &Path) -> Result<(), ItemError> {
        self.calls.lock().unwrap().push(path.to_path_buf());
        if self.fail {
            return Err(ItemError::no_trash());
        }
        let to = self.aside.join(path.file_name().unwrap());
        place_no_replace(path, &to).map_err(|_| ItemError::new(ItemCode::Failed, "aside"))
    }
}

#[tokio::test]
async fn replace_moves_the_old_one_away_first() {
    let t = tempfile::tempdir().unwrap();
    let aside = t.path().join("aside");
    fs::create_dir(&aside).unwrap();
    let dest = t.path().join("x.txt");
    fs::write(&dest, b"old").unwrap();
    let r = Aside {
        aside: aside.clone(),
        fail: false,
        calls: Mutex::new(Vec::new()),
    };
    let placed = write_part_then_place(&dest, &b"new"[..], None, OnExists::ReplaceVia(&r))
        .await
        .unwrap();
    assert_eq!(placed, dest);
    assert_eq!(*r.calls.lock().unwrap(), vec![dest.clone()]);
    assert_eq!(fs::read(&dest).unwrap(), b"new");
    assert_eq!(fs::read(aside.join("x.txt")).unwrap(), b"old");
}

#[tokio::test]
async fn a_failed_replace_leaves_the_old_one() {
    let t = tempfile::tempdir().unwrap();
    let dest = t.path().join("x.txt");
    fs::write(&dest, b"old").unwrap();
    let r = Aside {
        aside: t.path().into(),
        fail: true,
        calls: Mutex::new(Vec::new()),
    };
    let e = write_part_then_place(&dest, &b"new"[..], None, OnExists::ReplaceVia(&r))
        .await
        .unwrap_err();
    assert_eq!(e, ItemError::no_trash());
    assert_eq!(fs::read(&dest).unwrap(), b"old");
    assert!(part_files(t.path()).is_empty());
}

/// Finds the old one already gone: something else took it away first.
struct AlreadyGone;

#[async_trait::async_trait]
impl Replacer for AlreadyGone {
    async fn replace_out(&self, path: &Path) -> Result<(), ItemError> {
        fs::remove_file(path).unwrap();
        Err(ItemError::gone())
    }
}

#[tokio::test]
async fn an_old_one_already_gone_is_replaced_all_the_same() {
    let t = tempfile::tempdir().unwrap();
    let dest = t.path().join("x.txt");
    fs::write(&dest, b"old").unwrap();
    let placed =
        write_part_then_place(&dest, &b"new"[..], None, OnExists::ReplaceVia(&AlreadyGone))
            .await
            .unwrap();
    assert_eq!(placed, dest);
    assert_eq!(fs::read(&dest).unwrap(), b"new");
    assert!(part_files(t.path()).is_empty());
}

fn walked(root: &Path) -> Vec<(String, EntryKind, u64)> {
    walk_no_follow(root)
        .map(|e| {
            let e = e.unwrap();
            (e.rel, e.kind, e.len)
        })
        .collect()
}

#[test]
fn walking_a_file_gives_only_it() {
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("a.txt");
    fs::write(&f, b"abc").unwrap();
    assert_eq!(walked(&f), vec![(String::new(), EntryKind::File, 3)]);
}

#[test]
fn walking_a_folder_goes_depth_first_in_name_order() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    fs::create_dir_all(root.join("b/inner")).unwrap();
    fs::create_dir(root.join("a")).unwrap();
    fs::write(root.join("c.txt"), b"cc").unwrap();
    fs::write(root.join("a/z.txt"), b"z").unwrap();
    fs::write(root.join("b/inner/y.txt"), b"yyyy").unwrap();
    fs::write(root.join("b/x.txt"), b"x").unwrap();
    assert_eq!(
        walked(&root),
        vec![
            (String::new(), EntryKind::Dir, 0),
            ("a".into(), EntryKind::Dir, 0),
            ("a/z.txt".into(), EntryKind::File, 1),
            ("b".into(), EntryKind::Dir, 0),
            ("b/inner".into(), EntryKind::Dir, 0),
            ("b/inner/y.txt".into(), EntryKind::File, 4),
            ("b/x.txt".into(), EntryKind::File, 1),
            ("c.txt".into(), EntryKind::File, 2),
        ]
    );
    let first = walk_no_follow(&root).nth(2).unwrap().unwrap();
    assert_eq!(first.path, root.join("a").join("z.txt"));
}

#[cfg(unix)]
#[test]
fn walking_does_not_follow_links() {
    let t = tempfile::tempdir().unwrap();
    let outside = t.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret.txt"), b"s").unwrap();
    let root = t.path().join("root");
    fs::create_dir(&root).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
    let got = walked(&root);
    assert_eq!(got.len(), 2);
    assert_eq!((got[1].0.as_str(), got[1].1), ("link", EntryKind::Link));
}

#[cfg(unix)]
#[test]
fn an_unreadable_folder_is_one_error_and_the_walk_goes_on() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    fs::create_dir_all(root.join("closed")).unwrap();
    fs::write(root.join("closed/hidden.txt"), b"h").unwrap();
    fs::write(root.join("open.txt"), b"o").unwrap();
    fs::set_permissions(root.join("closed"), fs::Permissions::from_mode(0o000)).unwrap();
    let got: Vec<_> = walk_no_follow(&root).collect();
    fs::set_permissions(root.join("closed"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(got.len(), 4, "{got:?}");
    assert_eq!(got[1].as_ref().unwrap().rel, "closed");
    assert!(got[2].is_err());
    assert_eq!(got[3].as_ref().unwrap().rel, "open.txt");
}

#[cfg(unix)]
#[test]
fn errors_come_with_the_path_they_are_about() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("root");
    fs::create_dir_all(root.join("closed")).unwrap();
    fs::write(root.join("closed/hidden.txt"), b"h").unwrap();
    fs::set_permissions(root.join("closed"), fs::Permissions::from_mode(0o000)).unwrap();
    let got: Vec<_> = walk_no_follow_with_paths(&root).collect();
    fs::set_permissions(root.join("closed"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(got.len(), 3, "{got:?}");
    let (path, e) = got[2].as_ref().unwrap_err();
    assert_eq!(path, &root.join("closed"));
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);

    // An item that cannot be read itself: its folder can be listed but not searched.
    fs::set_permissions(root.join("closed"), fs::Permissions::from_mode(0o444)).unwrap();
    let got: Vec<_> = walk_no_follow_with_paths(&root.join("closed")).collect();
    fs::set_permissions(root.join("closed"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(got.len(), 2, "{got:?}");
    let (path, _) = got[1].as_ref().unwrap_err();
    assert_eq!(path, &root.join("closed").join("hidden.txt"));
}

#[test]
fn a_missing_root_is_an_error_with_its_path() {
    let t = tempfile::tempdir().unwrap();
    let gone = t.path().join("gone");
    let got: Vec<_> = walk_no_follow_with_paths(&gone).collect();
    assert_eq!(got.len(), 1);
    let (path, e) = got[0].as_ref().unwrap_err();
    assert_eq!(path, &gone);
    assert_eq!(e.kind(), io::ErrorKind::NotFound);
    let plain: Vec<_> = walk_no_follow(&gone).collect();
    let message = plain[0].as_ref().unwrap_err().to_string();
    assert!(message.contains(&gone.display().to_string()), "{message}");
}

/// A part file named as a transfer names its own, holding `body`.
fn part_with(dir: &Path, body: &[u8]) -> PathBuf {
    let part = dir.join(".x.txt.alweice-part-01JF0000000000000000000000-1");
    fs::write(&part, body).unwrap();
    part
}

#[tokio::test]
async fn place_part_puts_a_part_at_a_free_name() {
    let t = tempfile::tempdir().unwrap();
    let part = part_with(t.path(), b"new");
    let dest = t.path().join("x.txt");
    let placed = place_part(&part, &dest, OnExists::Fail).await.unwrap();
    assert_eq!(placed, dest);
    assert_eq!(fs::read(&dest).unwrap(), b"new");
    assert!(!part.exists());
}

#[tokio::test]
async fn place_part_leaves_the_part_when_the_name_is_taken() {
    let t = tempfile::tempdir().unwrap();
    let part = part_with(t.path(), b"new");
    let dest = t.path().join("x.txt");
    fs::write(&dest, b"old").unwrap();
    let e = place_part(&part, &dest, OnExists::Fail).await.unwrap_err();
    assert_eq!(e.code, ItemCode::SkippedNewConflict);
    assert_eq!(e.code_str(), "SKIPPED_NEW_CONFLICT");
    assert_eq!(fs::read(&dest).unwrap(), b"old");
    assert_eq!(fs::read(&part).unwrap(), b"new");
}

#[tokio::test]
async fn place_part_keeps_both() {
    let t = tempfile::tempdir().unwrap();
    let part = part_with(t.path(), b"new");
    let dest = t.path().join("x.txt");
    fs::write(&dest, b"old").unwrap();
    let placed = place_part(&part, &dest, OnExists::KeepBoth).await.unwrap();
    assert_eq!(placed, t.path().join("x (1).txt"));
    assert_eq!(fs::read(&placed).unwrap(), b"new");
    assert_eq!(fs::read(&dest).unwrap(), b"old");
    assert!(!part.exists());
}

#[tokio::test]
async fn place_part_hands_the_old_one_to_the_replacer() {
    let t = tempfile::tempdir().unwrap();
    let aside = t.path().join("aside");
    fs::create_dir(&aside).unwrap();
    let part = part_with(t.path(), b"new");
    let dest = t.path().join("x.txt");
    fs::write(&dest, b"old").unwrap();
    let r = Aside {
        aside: aside.clone(),
        fail: false,
        calls: Mutex::new(Vec::new()),
    };
    let placed = place_part(&part, &dest, OnExists::ReplaceVia(&r))
        .await
        .unwrap();
    assert_eq!(placed, dest);
    assert_eq!(*r.calls.lock().unwrap(), vec![dest.clone()]);
    assert_eq!(fs::read(&dest).unwrap(), b"new");
    assert_eq!(fs::read(aside.join("x.txt")).unwrap(), b"old");
    assert!(!part.exists());
}

#[test]
fn an_edits_part_file_has_its_own_name_and_goes_when_dropped() {
    let t = tempfile::tempdir().unwrap();
    let dest = t.path().join("a.txt");
    let part = PartFile::beside_edited(&dest).unwrap();
    let path = part.path().to_path_buf();
    assert_eq!(path.parent(), Some(t.path()));
    let name = path.file_name().unwrap().to_str().unwrap();
    let id = name.strip_prefix(".a.txt.alweice-edit-").unwrap();
    assert_eq!(id.len(), 32, "{name}");
    assert!(id.bytes().all(|b| b.is_ascii_hexdigit()), "{name}");
    assert_eq!(edited_name(name), Some("a.txt"));
    fs::write(&path, b"half").unwrap();
    drop(part);
    assert!(!path.exists());
}

#[test]
fn a_long_name_is_cut_to_leave_room() {
    let cut = |os, name: &str| with_room(os, OsStr::new(name), 47);
    let (fits, long) = ("a".repeat(208), "a".repeat(209));
    let chinese = "中".repeat(70);
    for os in [Os::Linux, Os::Windows] {
        assert_eq!(cut(os, &fits), OsStr::new(&fits));
        assert_eq!(cut(os, &long), OsStr::new(&fits));
    }
    assert_eq!(cut(Os::Windows, &chinese), OsStr::new(&chinese));
    assert_eq!(cut(Os::Linux, &chinese), OsStr::new(&"中".repeat(69)));
}
