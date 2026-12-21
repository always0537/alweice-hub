//! `unix_mode` on a real file: the permission bits on Linux, nothing on Windows.

use std::fs;

use hub_platform::unix_mode;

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
