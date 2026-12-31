use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use hub_base::log::Log;

use super::{Ctx, Target, Turns, hash, remove, write};
use crate::manage::Os;
use crate::manage::protect::Protected;

#[tokio::test(start_paused = true)]
async fn a_file_has_one_turn_at_a_time_and_is_forgotten_after() {
    let turns = Arc::new(Turns::default());
    let first = turns.turn("a".to_string()).await;
    let other = turns.turn("b".to_string()).await;
    let mut waiting = tokio::spawn({
        let turns = turns.clone();
        async move { turns.turn("a".to_string()).await }
    });
    let early = tokio::time::timeout(Duration::from_secs(1), &mut waiting).await;
    assert!(early.is_err());
    drop(first);
    let second = waiting.await.unwrap();
    assert_eq!(turns.kept(), 2);
    drop((second, other));
    assert_eq!(turns.kept(), 0);
}

fn mode(path: &Path) -> u32 {
    hub_platform::unix_mode(&fs::metadata(path).unwrap()).unwrap_or(0)
}

#[test]
fn only_a_new_file_gets_the_mode_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("data");
    fs::create_dir(&data_dir).unwrap();
    let ctx = Ctx {
        protected: Protected::new(Os::Linux, &data_dir, None, &[]),
        log: Log::new(&data_dir),
        data_dir,
        limit: 100,
    };
    let save = |name: &str, base: Option<&str>, new_mode: Option<u32>| {
        let path = dir.path().join(name);
        let target = Target::of(&path).unwrap();
        write(&ctx, &target, base, new_mode, |_| Ok(b"new".to_vec())).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new", "{name}");
        path
    };
    let on_linux = |mode: u32| if cfg!(unix) { mode } else { 0 };

    assert_eq!(mode(&save("private", None, Some(0o600))), on_linux(0o600));

    let plain = dir.path().join("plain");
    fs::write(&plain, "").unwrap();
    assert_eq!(mode(&save("as-any", None, None)), mode(&plain));

    let there = dir.path().join("there");
    fs::write(&there, "old").unwrap();
    hub_platform::set_unix_mode(&there, 0o640).unwrap();
    save("there", Some(&hash(b"old")), Some(0o600));
    assert_eq!(mode(&there), on_linux(0o640));
}

#[test]
fn a_link_and_its_file_are_one_target() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let key = |path: &Path| hub_platform::dir_key(&Target::of(path).unwrap().path);
    fs::create_dir(at("sub")).unwrap();
    fs::write(at("a.txt"), "").unwrap();
    fs::write(at("b.txt"), "").unwrap();
    let same = at("sub").join("..").join("a.txt");
    assert_eq!(key(&same), key(&at("a.txt")));
    assert_ne!(key(&at("b.txt")), key(&at("a.txt")));

    for to in ["a.txt", "missing.txt"] {
        let link = at("sub").join(to);
        let target = Path::new("..").join(to);
        match hub_platform::make_link(&target.to_string_lossy(), &link) {
            Ok(()) => assert_eq!(key(&link), key(&at(to)), "{to}"),
            Err(e) if e.kind() == ErrorKind::Unsupported => {
                eprintln!("skipped: cannot make links here: {e}");
            }
            Err(e) => panic!("{e}"),
        }
    }
}

fn ctx_in(dir: &Path) -> Ctx {
    let data_dir = dir.join("data");
    fs::create_dir(&data_dir).unwrap();
    Ctx {
        protected: Protected::new(Os::Linux, &data_dir, None, &[]),
        log: Log::new(&data_dir),
        data_dir,
        limit: 100,
    }
}

#[test]
fn a_link_stays_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx_in(dir.path());
    let (path, link) = (dir.path().join("a.md"), dir.path().join("link.md"));
    fs::write(&path, "old").unwrap();
    match hub_platform::make_link(&path.to_string_lossy(), &link) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::Unsupported => {
            eprintln!("skipped: cannot make links here: {e}");
            return;
        }
        Err(e) => panic!("{e}"),
    }
    let is_link = || fs::symlink_metadata(&link).unwrap().is_symlink();
    let target = Target::of(&link).unwrap();
    let new = |_: Option<&[u8]>| Ok(b"new".to_vec());
    write(&ctx, &target, Some(&hash(b"old")), None, new).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"new");
    assert!(is_link());
    remove(&ctx, &target, &hash(b"new")).unwrap();
    assert!(!path.exists());
    assert!(is_link());
}

fn set_read_only(path: &Path, read_only: bool) {
    let mut permissions = fs::metadata(path).unwrap().permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(if read_only { 0o444 } else { 0o644 });
    }
    #[cfg(windows)]
    permissions.set_readonly(read_only);
    fs::set_permissions(path, permissions).unwrap();
}

#[test]
fn a_read_only_file_stays() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = ctx_in(dir.path());
    let folder = dir.path().join("work");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("CLAUDE.md");
    fs::write(&path, "old").unwrap();
    set_read_only(&path, true);
    if fs::File::options().write(true).open(&path).is_ok() {
        eprintln!("skipped: this user can write every file");
        return;
    }
    let target = Target::of(&path).unwrap();
    let base = hash(b"old");
    let written = write(&ctx, &target, Some(&base), None, |_| Ok(b"new".to_vec()));
    let refused = [written.map(|_| ()), remove(&ctx, &target, &base)];
    let there = fs::read(&path);
    let names: Vec<_> = fs::read_dir(&folder).unwrap().collect();
    if path.exists() {
        set_read_only(&path, false);
    }
    for refused in refused {
        let e = refused.unwrap_err();
        assert_eq!((e.status.as_u16(), e.code), (400, "PERMISSION_DENIED"));
    }
    assert_eq!(there.unwrap(), b"old");
    assert_eq!(names.len(), 1);
}
