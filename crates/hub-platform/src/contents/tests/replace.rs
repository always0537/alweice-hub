use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::{ReplacePaths, Replaced, replace_contents};

pub(crate) struct Place {
    _root: tempfile::TempDir,
    pub(crate) dir: PathBuf,
    pub(crate) target: PathBuf,
    pub(crate) far: PathBuf,
}

pub(crate) fn place() -> Place {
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
    pub(crate) fn replace(
        &self,
        content: &[u8],
        unchanged: &dyn Fn() -> bool,
    ) -> io::Result<Replaced> {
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

    pub(crate) fn assert_only(&self, names: &[&str]) {
        assert_eq!(names_in(&self.dir), names);
        if self.far.exists() {
            assert_eq!(names_in(&self.far), Vec::<String>::new());
        }
    }
}

pub(crate) fn names_in(dir: &Path) -> Vec<String> {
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
pub(crate) fn is_root() -> bool {
    // SAFETY: geteuid(2) is always safe.
    unsafe { libc::geteuid() == 0 }
}

#[cfg(windows)]
pub(crate) fn icacls(path: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("icacls")
        .arg(path)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[cfg(windows)]
pub(crate) fn take_no_new_file(dir: &Path) {
    icacls(dir, &["/deny", "*S-1-1-0:(WD)"]);
}
