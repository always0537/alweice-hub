use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

use crate::Replaced;
use crate::contents::tests::replace::{is_root, names_in, place};

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

const ATTRIBUTE: &std::ffi::CStr = c"user.alweice-test";

fn set_attribute(path: &Path, value: &[u8]) -> bool {
    let path = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: both strings are NUL-terminated and `value` is `value.len()` bytes long.
    let rc = unsafe {
        libc::setxattr(
            path.as_ptr(),
            ATTRIBUTE.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
        )
    };
    rc == 0
}

fn attribute(path: &Path) -> Vec<u8> {
    let path = CString::new(path.as_os_str().as_bytes()).unwrap();
    let mut buf = vec![0u8; 64];
    // SAFETY: as in `set_attribute`; `buf` has room for `buf.len()` bytes.
    let n = unsafe {
        libc::getxattr(
            path.as_ptr(),
            ATTRIBUTE.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    buf.truncate(usize::try_from(n).expect("the attribute is there"));
    buf
}

#[test]
fn mode_owner_and_attributes_stay() {
    for mode in [0o755, 0o600, 0o4755] {
        let p = place();
        let has_attributes = set_attribute(&p.target, b"kept");
        set_mode(&p.target, mode);
        let before = fs::metadata(&p.target).unwrap();
        assert_eq!(p.replace(b"new", &|| true).unwrap(), Replaced::Done);
        let after = fs::metadata(&p.target).unwrap();
        assert_ne!(after.ino(), before.ino(), "swapped, not written to");
        assert_eq!(after.mode() & 0o7777, mode);
        assert_eq!((after.uid(), after.gid()), (before.uid(), before.gid()));
        if has_attributes {
            assert_eq!(attribute(&p.target), b"kept");
        }
        assert_eq!(fs::read(&p.target).unwrap(), b"new");
    }
}

#[test]
fn a_hard_link_keeps_its_inode_and_mode() {
    let p = place();
    let other = p.dir.join("b.txt");
    fs::hard_link(&p.target, &other).unwrap();
    set_mode(&p.target, 0o4755);
    let before = fs::metadata(&p.target).unwrap().ino();
    p.replace(b"new", &|| true).unwrap();
    let after = fs::metadata(&p.target).unwrap();
    assert_eq!(after.ino(), before);
    assert_eq!(after.mode() & 0o7777, 0o4755);
}

#[test]
fn a_folder_that_takes_no_new_file() {
    if is_root() {
        return;
    }
    let p = place();
    set_mode(&p.target, 0o644);
    set_mode(&p.dir, 0o555);
    let done = p.replace(b"new", &|| names_in(&p.far) == ["a.txt.copy"]);
    set_mode(&p.dir, 0o755);
    assert_eq!(done.unwrap(), Replaced::Done);
    assert_eq!(fs::read(&p.target).unwrap(), b"new");
    p.assert_only(&["a.txt"]);
}
