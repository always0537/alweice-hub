//! `replace_contents` on a real file system: the content changes and nothing else does.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use hub_platform::{ReplacePaths, Replaced, replace_contents};

struct Place {
    _root: tempfile::TempDir,
    dir: PathBuf,
    target: PathBuf,
    far: PathBuf,
}

/// A folder with only `a.txt` in it, and a place for copies elsewhere.
fn place() -> Place {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("dir");
    fs::create_dir(&dir).unwrap();
    let target = dir.join("a.txt");
    fs::write(&target, b"old").unwrap();
    Place {
        far: root.path().join("hub").join("copies"),
        _root: root,
        dir,
        target,
    }
}

impl Place {
    fn replace(&self, content: &[u8], unchanged: &dyn Fn() -> bool) -> io::Result<Replaced> {
        replace_contents(
            &self.target,
            content,
            &ReplacePaths {
                temp: &self.dir.join(".a.txt.temp"),
                aside: &self.dir.join(".a.txt.aside"),
                copy: &self.dir.join("a.txt.copy"),
                far_copy: &self.far.join("a.txt.copy"),
            },
            unchanged,
        )
    }

    fn assert_only(&self, names: &[&str]) {
        assert_eq!(names_in(&self.dir), names);
        if self.far.exists() {
            assert_eq!(names_in(&self.far), Vec::<String>::new());
        }
    }
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn the_content_is_replaced() {
    let p = place();
    for content in [&b"new, and longer"[..], b"n", b""] {
        assert_eq!(p.replace(content, &|| true).unwrap(), Replaced::Done);
        assert_eq!(fs::read(&p.target).unwrap(), content);
        p.assert_only(&["a.txt"]);
    }
}

#[test]
fn a_read_only_file_is_not_replaced() {
    #[cfg(unix)]
    if is_root() {
        return;
    }
    let p = place();
    let writable = fs::metadata(&p.target).unwrap().permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&p.target, read_only).unwrap();
    let e = p.replace(b"new", &|| true).unwrap_err();
    // Windows does not delete a read-only file.
    fs::set_permissions(&p.target, writable).unwrap();
    assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(fs::read(&p.target).unwrap(), b"old");
    p.assert_only(&["a.txt"]);
}

#[test]
fn both_names_of_a_hard_link_change() {
    let p = place();
    let other = p.dir.join("b.txt");
    fs::hard_link(&p.target, &other).unwrap();
    assert_eq!(p.replace(b"new", &|| true).unwrap(), Replaced::Done);
    assert_eq!(fs::read(&p.target).unwrap(), b"new");
    assert_eq!(fs::read(&other).unwrap(), b"new");
    p.assert_only(&["a.txt", "b.txt"]);
}

#[test]
fn a_file_changed_meanwhile_is_left_alone() {
    let p = place();
    assert_eq!(p.replace(b"new", &|| false).unwrap(), Replaced::Changed);
    assert_eq!(fs::read(&p.target).unwrap(), b"old");
    p.assert_only(&["a.txt"]);

    #[cfg(unix)]
    let names = {
        fs::hard_link(&p.target, p.dir.join("b.txt")).unwrap();
        ["a.txt", "b.txt"]
    };
    #[cfg(windows)]
    let names = {
        take_no_new_file(&p.dir);
        ["a.txt"]
    };
    assert_eq!(p.replace(b"new", &|| false).unwrap(), Replaced::Changed);
    assert_eq!(fs::read(&p.target).unwrap(), b"old");
    p.assert_only(&names);
}

#[cfg(unix)]
fn is_root() -> bool {
    // SAFETY: geteuid(2) is always safe.
    unsafe { libc::geteuid() == 0 }
}

#[cfg(unix)]
mod linux {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    use super::*;

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    const ATTRIBUTE: &std::ffi::CStr = c"user.alweice-test";

    /// `false` where the file system has no `user.` attributes.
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
        let done = p.replace(b"new", &|| {
            // By now the copy is made, and not beside the file.
            names_in(&p.far) == ["a.txt.copy"]
        });
        set_mode(&p.dir, 0o755);
        assert_eq!(done.unwrap(), Replaced::Done);
        assert_eq!(fs::read(&p.target).unwrap(), b"new");
        p.assert_only(&["a.txt"]);
    }
}

/// Denies making files in `dir`, and nothing else.
#[cfg(windows)]
fn take_no_new_file(dir: &Path) {
    windows::icacls(dir, &["/deny", "*S-1-1-0:(WD)"]);
}

#[cfg(windows)]
mod windows {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::process::Command;

    use super::*;

    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;
    const HIDDEN: u32 = 2;

    pub(super) fn icacls(path: &Path, args: &[&str]) -> String {
        let out = Command::new("icacls")
            .arg(path)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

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
        assert!(hub_platform::is_file_in_use(&e), "{e:?}");
        assert_eq!(fs::read(&p.target).unwrap(), b"old");
        p.assert_only(&["a.txt"]);
    }

    #[test]
    fn a_file_that_may_be_written_but_not_deleted() {
        let p = place();
        icacls(&p.target, &["/deny", "*S-1-1-0:(DE)"]);
        icacls(&p.dir, &["/deny", "*S-1-1-0:(DC)"]);
        assert!(fs::remove_file(&p.target).is_err());
        // Only what is there may not be deleted: the files made on the way are this user's own.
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
}
