use std::fmt;
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::Path;

pub const LOCK_FILE: &str = "install.lock";

pub const BUSY: &str = "Another install or uninstall is running. Try again when it finishes.";

#[derive(Debug)]
pub struct Guard {
    _file: File,
}

#[derive(Debug)]
pub enum LockError {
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

pub fn acquire(dir: &Path) -> Result<Guard, LockError> {
    fs::create_dir_all(dir).map_err(LockError::Io)?;
    // Never read or written: on Windows another process cannot read a locked file.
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

#[cfg(test)]
mod tests;
