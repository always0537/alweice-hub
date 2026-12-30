//! Windows: shells in terminals of their own. Not made yet.

use std::io;

use crate::pty::{Open, Opened, ShellInfo};

pub(crate) fn shells() -> Vec<ShellInfo> {
    Vec::new()
}

pub(crate) fn open(_o: &Open) -> io::Result<Opened> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "terminals are not available yet",
    ))
}
