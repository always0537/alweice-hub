//! Helpers shared by the implementations.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::NO_HOME_MESSAGE;

pub(crate) fn home_from(value: Option<OsString>) -> io::Result<PathBuf> {
    match value {
        Some(v) if !v.is_empty() => Ok(PathBuf::from(v)),
        _ => Err(io::Error::new(io::ErrorKind::NotFound, NO_HOME_MESSAGE)),
    }
}

/// `<name>.<pid>.<n>.tmp` next to `path`.
fn temp_path(path: &Path) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?;
    let mut tmp = name.to_os_string();
    tmp.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    Ok(path.with_file_name(tmp))
}

/// Writes `bytes` into a new temporary file made by `create_tmp` (which must create it, with its
/// final permissions, and fail when it exists), then renames it over `path`. A reader never sees
/// half a file; on failure the temporary file is removed.
pub(crate) fn replace_file(
    path: &Path,
    bytes: &[u8],
    create_tmp: impl FnOnce(&Path) -> io::Result<File>,
) -> io::Result<()> {
    replace_file_via(&temp_path(path)?, path, bytes, create_tmp)
}

fn replace_file_via(
    tmp: &Path,
    path: &Path,
    bytes: &[u8],
    create_tmp: impl FnOnce(&Path) -> io::Result<File>,
) -> io::Result<()> {
    // The name holds this process's pid and an in-process counter, so an existing file was left
    // by a crashed process that had the same pid.
    let _ = fs::remove_file(tmp);
    let result = (|| {
        let mut file = create_tmp(tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

#[cfg(test)]
pub(crate) fn tmp_leftovers(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".tmp"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_from_value() {
        assert_eq!(
            home_from(Some(OsString::from("/h/u"))).unwrap(),
            PathBuf::from("/h/u")
        );
    }

    #[test]
    fn home_missing_or_empty_is_an_error() {
        for value in [None, Some(OsString::new())] {
            let err = home_from(value).unwrap_err();
            assert_eq!(err.to_string(), "Cannot find the home folder.");
        }
    }

    #[test]
    fn a_leftover_tmp_with_the_same_name_does_not_block() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("f");
        let tmp = temp_path(&target).unwrap();
        fs::write(&tmp, b"left by a crash").unwrap();
        replace_file_via(&tmp, &target, b"x", |tmp| File::create_new(tmp)).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"x");
        assert!(tmp_leftovers(dir.path()).is_empty());
    }

    #[test]
    fn replace_file_removes_tmp_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("f");
        let err = replace_file(&target, b"x", |tmp| {
            File::create_new(tmp)?;
            Err(io::Error::other("boom"))
        })
        .unwrap_err();
        assert_eq!(err.to_string(), "boom");
        assert!(tmp_leftovers(dir.path()).is_empty());
        assert!(!target.exists());
    }
}
