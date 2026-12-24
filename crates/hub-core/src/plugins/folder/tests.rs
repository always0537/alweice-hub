use super::*;

/// Writes `text` at `rel` under `root`, making the folders above it.
pub(crate) fn write(root: &Path, rel: &str, text: impl AsRef<[u8]>) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A link at `at` to `target`. Where this Windows user may not make one, a folder gets a
/// junction, which needs no right; for a file it is `false`, and says so.
pub(crate) fn link(target: &Path, at: &Path) -> bool {
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    match hub_platform::make_link(&target.to_string_lossy(), at) {
        Ok(()) => true,
        Err(e) if e.kind() == ErrorKind::Unsupported && target.is_dir() => {
            let made = std::process::Command::new("cmd")
                .args(["/d", "/c", "mklink", "/J"])
                .args([at, target].map(|path| path.to_string_lossy().replace('/', "\\")))
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
            true
        }
        Err(e) if e.kind() == ErrorKind::Unsupported => {
            eprintln!("skipped: cannot make links here: {e}");
            false
        }
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn a_path_stays_in_its_folder() {
    for (raw, path) in [
        (".", ""),
        ("./", ""),
        ("./a//b/", "a/b"),
        ("a/../b", "b"),
        ("./.hidden/x", ".hidden/x"),
    ] {
        assert_eq!(relative(raw).as_deref(), Some(path), "{raw}");
    }
    for raw in [
        "",
        "/etc",
        "..",
        "a/../../b",
        r"a\..\..\b",
        "C:/x",
        "./C:/x",
        "a/con",
        "a/b:stream",
        "a/.. /b",
        "a\0b",
    ] {
        assert_eq!(relative(raw), None, "{raw:?}");
    }
}

#[test]
fn a_path_is_spelled_as_on_the_disk() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "Skills/Foo/SKILL.md", "");
    let folder = Folder::open(dir.path()).unwrap();
    assert_eq!(folder.on_disk("skills/foo").unwrap(), "Skills/Foo");
    assert_eq!(folder.on_disk("").unwrap(), "");
}

#[test]
fn a_file_that_is_too_large_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let file = fs::File::create(dir.path().join("big")).unwrap();
    file.set_len(MAX_TEXT + 1).unwrap();
    let folder = Folder::open(dir.path()).unwrap();
    assert_eq!(folder.text("big").unwrap_err(), "big is too large");
}
