//! `unix_mode` and `create_new_with_mode` on a real file: the permission bits on Linux, nothing on
//! Windows.

use std::fs;

use hub_platform::{create_new_with_mode, unix_mode};

#[cfg(unix)]
#[test]
fn reads_the_permission_bits() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    fs::write(&file, b"a").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
    assert_eq!(unix_mode(&fs::metadata(&file).unwrap()), Some(0o640));
    fs::set_permissions(&file, fs::Permissions::from_mode(0o4755)).unwrap();
    assert_eq!(unix_mode(&fs::metadata(&file).unwrap()), Some(0o4755));
}

#[cfg(windows)]
#[test]
fn windows_has_none() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    fs::write(&file, b"a").unwrap();
    assert_eq!(unix_mode(&fs::metadata(&file).unwrap()), None);
    assert_eq!(unix_mode(&fs::metadata(dir.path()).unwrap()), None);
}

#[test]
fn a_file_is_made_with_a_mode() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    let mut made = create_new_with_mode(&file, 0o600).unwrap();
    // Asked of the open file: it has the mode before anything is written to it.
    let want = cfg!(unix).then_some(0o600);
    assert_eq!(unix_mode(&made.metadata().unwrap()), want);
    made.write_all(b"new").unwrap();
    drop(made);
    assert_eq!(fs::read(&file).unwrap(), b"new");

    let again = create_new_with_mode(&file, 0o600).unwrap_err();
    assert_eq!(again.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&file).unwrap(), b"new");
}
