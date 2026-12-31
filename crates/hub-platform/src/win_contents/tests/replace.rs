use std::fs;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::process::Command;

use crate::Replaced;
use crate::contents::tests::replace::{icacls, names_in, place, take_no_new_file};

const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;
const HIDDEN: u32 = 2;

#[test]
fn acl_and_attributes_stay() {
    let p = place();
    icacls(&p.target, &["/grant", "*S-1-5-32-546:(R)"]);
    let hide = Command::new("attrib").arg("+h").arg(&p.target).status();
    assert!(hide.unwrap().success());
    let acl = icacls(&p.target, &[]);
    let attributes = fs::metadata(&p.target).unwrap().file_attributes();
    assert_ne!(attributes & HIDDEN, 0);
    assert_eq!(p.replace(b"new", &|| true).unwrap(), Replaced::Done);
    assert_eq!(icacls(&p.target, &[]), acl);
    assert_eq!(
        fs::metadata(&p.target).unwrap().file_attributes(),
        attributes
    );
    assert_eq!(fs::read(&p.target).unwrap(), b"new");
    p.assert_only(&["a.txt"]);
}

#[test]
fn a_file_in_use_is_left_alone() {
    let p = place();
    let held = fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(&p.target)
        .unwrap();
    let e = p.replace(b"new", &|| true).unwrap_err();
    drop(held);
    assert!(crate::is_file_in_use(&e), "{e:?}");
    assert_eq!(fs::read(&p.target).unwrap(), b"old");
    p.assert_only(&["a.txt"]);
}

#[test]
fn a_file_that_may_be_written_but_not_deleted() {
    let p = place();
    icacls(&p.target, &["/deny", "*S-1-1-0:(DE)"]);
    icacls(&p.dir, &["/deny", "*S-1-1-0:(DC)"]);
    assert!(fs::remove_file(&p.target).is_err());
    let done = p.replace(b"new", &|| true);
    let names = names_in(&p.dir);
    icacls(&p.dir, &["/remove:d", "*S-1-1-0"]);
    icacls(&p.target, &["/remove:d", "*S-1-1-0"]);
    assert_eq!(done.unwrap(), Replaced::Done);
    assert_eq!(fs::read(&p.target).unwrap(), b"new");
    assert_eq!(names, ["a.txt"]);
}

#[test]
fn a_folder_that_takes_no_new_file_keeps_its_file() {
    let p = place();
    take_no_new_file(&p.dir);
    let done = p.replace(b"new", &|| names_in(&p.far) == ["a.txt.copy"]);
    assert_eq!(done.unwrap(), Replaced::Done);
    assert_eq!(fs::read(&p.target).unwrap(), b"new");
    p.assert_only(&["a.txt"]);
}
