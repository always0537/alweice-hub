//! `<folder>/install.lock`: one install-type command per folder at a time. The script's
//! `install`, `uninstall`, `web install` and `web uninstall` take it first and give up when
//! another one holds it.
//!
//! The lock is the operating system's exclusive file lock, written like the core's `core.lock`:
//! it goes away when the process ends, however it ends.

use std::fmt;
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::Path;

pub const LOCK_FILE: &str = "install.lock";

pub const BUSY: &str = "Another install or uninstall is running. Try again when it finishes.";

/// Holds the lock until dropped.
#[derive(Debug)]
pub struct Guard {
    _file: File,
}

#[derive(Debug)]
pub enum LockError {
    /// Another process holds the lock.
    Busy,
    Io(io::Error),
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LockError::Busy => f.write_str(BUSY),
            LockError::Io(e) => write!(f, "Can't take {LOCK_FILE}: {e}"),
        }
    }
}

impl std::error::Error for LockError {}

/// Takes `<dir>/install.lock`, creating `dir` when it does not exist. Never waits.
pub fn acquire(dir: &Path) -> Result<Guard, LockError> {
    fs::create_dir_all(dir).map_err(LockError::Io)?;
    // Only locked, never read or written: on Windows a locked file cannot be read by another
    // process.
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(LOCK_FILE))
        .map_err(LockError::Io)?;
    match file.try_lock() {
        Ok(()) => Ok(Guard { _file: file }),
        Err(TryLockError::WouldBlock) => Err(LockError::Busy),
        Err(TryLockError::Error(e)) => Err(LockError::Io(e)),
    }
}
