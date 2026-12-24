use super::*;

/// Writes `text` at `rel` under `root`, making the folders above it.
pub(crate) fn write(root: &Path, rel: &str, text: impl AsRef<[u8]>) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A link at `at` to `target`; `false`, and says so, where this Windows user may not make one.
pub(crate) fn link(target: &Path, at: &Path) -> bool {
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    match hub_platform::make_link(&target.to_string_lossy(), at) {
        Ok(()) => true,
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
fn a_file_that_is_too_large_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let file = fs::File::create(dir.path().join("big")).unwrap();
    file.set_len(MAX_TEXT + 1).unwrap();
    let folder = Folder::open(dir.path()).unwrap();
    assert_eq!(folder.text("big").unwrap_err(), "big is too large");
}
