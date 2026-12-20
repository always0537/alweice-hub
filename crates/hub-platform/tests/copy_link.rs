//! `copy_link` on a real file system: the new link holds the same target, and what it points
//! to is not copied.

use std::fs;

use hub_platform::copy_link;

#[cfg(unix)]
#[test]
fn copies_links_to_a_file_a_folder_and_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file.txt");
    fs::write(&file, b"text").unwrap();
    let folder = dir.path().join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("in.txt"), b"in").unwrap();
    let missing = dir.path().join("missing");
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();

    for (name, target) in [
        ("to-file", &file),
        ("to-folder", &folder),
        ("to-missing", &missing),
    ] {
        let link = dir.path().join(name);
        std::os::unix::fs::symlink(target, &link).unwrap();
        let copy = out.join(name);
        copy_link(&link, &copy).unwrap();
        assert!(fs::symlink_metadata(&copy).unwrap().is_symlink(), "{name}");
        assert_eq!(fs::read_link(&copy).unwrap(), fs::read_link(&link).unwrap());
    }
    assert_eq!(fs::read_dir(&out).unwrap().count(), 3);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn a_taken_name_is_already_exists() {
    use std::io::ErrorKind;
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink("anywhere", &link).unwrap();
    let taken = dir.path().join("taken");
    fs::write(&taken, b"mine").unwrap();
    let e = copy_link(&link, &taken).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&taken).unwrap(), b"mine");
}

#[cfg(windows)]
#[test]
fn copies_a_link_to_a_file_or_makes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file.txt");
    fs::write(&file, b"text").unwrap();
    let link = dir.path().join("link");
    if let Err(e) = std::os::windows::fs::symlink_file(&file, &link) {
        println!("skipped: this user cannot make a symbolic link here ({e})");
        return;
    }
    let copy = dir.path().join("copy");
    match copy_link(&link, &copy) {
        Ok(()) => {
            assert!(fs::symlink_metadata(&copy).unwrap().is_symlink());
            assert_eq!(fs::read_link(&copy).unwrap(), fs::read_link(&link).unwrap());
            assert_eq!(fs::read(&copy).unwrap(), b"text");
        }
        Err(_) => assert!(fs::symlink_metadata(&copy).is_err()),
    }
    let names: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
    assert!(names.len() <= 3);
}
