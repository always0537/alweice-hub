//! `create_trash_dir` on a real file system: a link at the folder's name is refused, and what it
//! points to is left as it was.

use std::fs;

use hub_platform::create_trash_dir;

#[cfg(unix)]
#[test]
fn a_link_is_refused_and_its_folder_left_alone() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let theirs = dir.path().join("theirs");
    fs::create_dir(&theirs).unwrap();
    fs::set_permissions(&theirs, fs::Permissions::from_mode(0o777)).unwrap();
    let trash = dir.path().join(".alweice-trash-12345678");
    std::os::unix::fs::symlink(&theirs, &trash).unwrap();
    assert!(create_trash_dir(&trash).is_err());
    let mode = fs::metadata(&theirs).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o777);
}

#[cfg(windows)]
#[test]
fn a_junction_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let theirs = dir.path().join("theirs");
    fs::create_dir(&theirs).unwrap();
    let trash = dir.path().join(".alweice-trash-12345678");
    let status = std::process::Command::new("cmd")
        .arg("/c")
        .arg("mklink")
        .arg("/J")
        .arg(&trash)
        .arg(&theirs)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    assert!(create_trash_dir(&trash).is_err());
    assert!(!hub_platform::has_hidden_attribute(
        &fs::metadata(&theirs).unwrap()
    ));
}

#[test]
fn a_folder_is_made() {
    let dir = tempfile::tempdir().unwrap();
    let trash = dir.path().join("a").join(".alweice-trash-12345678");
    create_trash_dir(&trash).unwrap();
    assert!(fs::symlink_metadata(&trash).unwrap().is_dir());
    create_trash_dir(&trash).unwrap();
}
