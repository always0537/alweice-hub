//! `rename_no_replace` on a real file system: it renames files, folders and links, and leaves
//! both sides alone when the new name is taken.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use hub_platform::rename_no_replace;

#[test]
fn renames_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let (from, to) = (dir.path().join("draft.md"), dir.path().join("final.md"));
    fs::write(&from, b"text").unwrap();
    rename_no_replace(&from, &to).unwrap();
    assert!(fs::symlink_metadata(&from).is_err());
    assert_eq!(fs::read(&to).unwrap(), b"text");
}

#[test]
fn renames_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let (from, to) = (dir.path().join("old"), dir.path().join("new"));
    fs::create_dir(&from).unwrap();
    fs::write(from.join("in.txt"), b"text").unwrap();
    rename_no_replace(&from, &to).unwrap();
    assert!(fs::symlink_metadata(&from).is_err());
    assert_eq!(fs::read(to.join("in.txt")).unwrap(), b"text");
}

#[cfg(unix)]
#[test]
fn renames_a_link_to_a_folder_not_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    fs::create_dir(&target).unwrap();
    let (from, to) = (dir.path().join("link"), dir.path().join("renamed"));
    std::os::unix::fs::symlink(&target, &from).unwrap();
    rename_no_replace(&from, &to).unwrap();
    assert!(fs::symlink_metadata(&from).is_err());
    assert!(fs::symlink_metadata(&to).unwrap().is_symlink());
    assert_eq!(fs::read_link(&to).unwrap(), target);
    assert!(target.is_dir());
}

fn make(path: &Path, is_dir: bool, text: &[u8]) {
    if is_dir {
        fs::create_dir(path).unwrap();
        fs::write(path.join("in.txt"), text).unwrap();
    } else {
        fs::write(path, text).unwrap();
    }
}

fn read(path: &Path, is_dir: bool) -> Vec<u8> {
    if is_dir {
        fs::read(path.join("in.txt")).unwrap()
    } else {
        fs::read(path).unwrap()
    }
}

#[test]
fn a_taken_name_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    for from_is_dir in [false, true] {
        for to_is_dir in [false, true] {
            let from = dir.path().join(format!("from-{from_is_dir}-{to_is_dir}"));
            let to = dir.path().join(format!("to-{from_is_dir}-{to_is_dir}"));
            make(&from, from_is_dir, b"from");
            make(&to, to_is_dir, b"to");
            let err = rename_no_replace(&from, &to).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::AlreadyExists, "{from:?} -> {to:?}");
            assert_eq!(read(&from, from_is_dir), b"from");
            assert_eq!(read(&to, to_is_dir), b"to");
        }
    }
}

#[test]
fn renames_past_260_characters() {
    let dir = tempfile::tempdir().unwrap();
    let deep = dir.path().join("d".repeat(200)).join("e".repeat(100));
    fs::create_dir_all(&deep).unwrap();
    let (from, to) = (deep.join("draft.md"), deep.join("final.md"));
    fs::write(&from, b"text").unwrap();
    assert!(to.as_os_str().len() > 300);
    rename_no_replace(&from, &to).unwrap();
    assert_eq!(fs::read(&to).unwrap(), b"text");
    fs::write(&from, b"again").unwrap();
    let err = rename_no_replace(&from, &to).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::AlreadyExists);
}
