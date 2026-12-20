//! `has_hidden_attribute` on a real file: what `attrib +h` sets on Windows, never anything on
//! Linux (a leading dot is the caller's rule, not a file system mark).

use std::fs;

use hub_platform::has_hidden_attribute;

#[cfg(unix)]
#[test]
fn linux_marks_nothing_hidden() {
    let dir = tempfile::tempdir().unwrap();
    for name in [".dot", "plain"] {
        let path = dir.path().join(name);
        fs::write(&path, b"x").unwrap();
        assert!(!has_hidden_attribute(&fs::symlink_metadata(&path).unwrap()));
    }
    assert!(!has_hidden_attribute(
        &fs::symlink_metadata(dir.path()).unwrap()
    ));
}

#[cfg(windows)]
#[test]
fn windows_reads_the_hidden_attribute() {
    let dir = tempfile::tempdir().unwrap();
    let hidden = dir.path().join("hidden.txt");
    let plain = dir.path().join(".plain");
    fs::write(&hidden, b"x").unwrap();
    fs::write(&plain, b"x").unwrap();
    let status = std::process::Command::new("attrib")
        .arg("+h")
        .arg(&hidden)
        .status()
        .unwrap();
    assert!(status.success());
    assert!(has_hidden_attribute(
        &fs::symlink_metadata(&hidden).unwrap()
    ));
    assert!(!has_hidden_attribute(
        &fs::symlink_metadata(&plain).unwrap()
    ));
}
