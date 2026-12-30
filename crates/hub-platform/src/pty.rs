//! Shells in terminals of their own: which ones this machine has, opening one in a folder,
//! reading and writing it, its size, the programs open in it, ending it.
//!
//! Not part of [`crate::Platform`]: only the terminals need it, so they are handed a [`PtyHost`].
//! Every function may block; the caller picks the thread.

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::Arc;

#[cfg(any(test, feature = "fake"))]
mod fake;
#[cfg(test)]
mod tests;

#[cfg(any(test, feature = "fake"))]
pub use fake::{FakePty, FakePtyHost};

#[cfg(unix)]
use crate::unix_pty as os_pty;
#[cfg(windows)]
use crate::win_pty as os_pty;

/// A shell [`PtyHost::open`] can open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellInfo {
    pub id: &'static str,
    /// What the user sees.
    pub name: String,
}

/// What to open.
#[derive(Debug, Clone, Copy)]
pub struct Open<'a> {
    /// The `id` of one of [`PtyHost::shells`]; never a path.
    pub shell: &'a str,
    pub cwd: &'a Path,
    pub cols: u16,
    pub rows: u16,
    /// Added to this process's environment.
    pub env: &'a [(&'a str, &'a OsStr)],
}

/// An open shell.
pub struct Opened {
    pub pty: Arc<dyn Pty>,
    /// What the shell and its programs print. Must be read until its end, also after
    /// [`Pty::end`], or the last lines are lost. It may stay open after the shell has exited:
    /// [`Pty::wait`] tells when that happens.
    pub reader: Box<dyn Read + Send>,
    /// What the user types.
    pub writer: Box<dyn Write + Send>,
}

/// A program open in a terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub pid: u32,
    pub name: String,
}

pub trait PtyHost: Send + Sync {
    /// The shells of this machine, looked up on every call.
    fn shells(&self) -> Vec<ShellInfo>;
    /// Fails when `cwd` is not a folder or there is no such shell.
    fn open(&self, o: &Open) -> io::Result<Opened>;
}

/// Dropping it closes the terminal, as closing its window would, without waiting for anything.
pub trait Pty: Send + Sync {
    fn resize(&self, cols: u16, rows: u16) -> io::Result<()>;
    /// What the shell started and is still running, without the shell. Window programs and what
    /// they started (Windows) and programs that left the terminal (Linux) are not listed.
    fn programs(&self) -> io::Result<Vec<Program>>;
    /// Closes the terminal and ends the shell and its [`Pty::programs`]. Waits up to 3 s; when
    /// some are still running then, the error names them. May be called again.
    fn end(&self) -> io::Result<()>;
    /// Waits until the shell has exited.
    fn wait(&self) -> io::Result<()>;
}

/// The shells and terminals of this machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct Os;

impl PtyHost for Os {
    fn shells(&self) -> Vec<ShellInfo> {
        os_pty::shells()
    }

    fn open(&self, o: &Open) -> io::Result<Opened> {
        check_size(o.cols, o.rows)?;
        if !std::fs::metadata(o.cwd)?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        os_pty::open(o)
    }
}

/// A terminal has at least one cell; Windows counts them in an `i16`.
pub(crate) fn check_size(cols: u16, rows: u16) -> io::Result<()> {
    let fits = |n: u16| (1..=i16::MAX as u16).contains(&n);
    if fits(cols) && fits(rows) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("not a terminal size: {cols}x{rows}"),
        ))
    }
}

/// The error of a [`PtyHost::open`] whose `shell` is not one of the shells.
pub(crate) fn no_such_shell(id: &str) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, format!("no shell {id:?}"))
}

/// The error of a [`Pty::end`] that left `programs` running.
pub(crate) fn still_running(programs: &[Program]) -> io::Error {
    let names: Vec<&str> = programs.iter().map(|p| p.name.as_str()).collect();
    io::Error::other(format!("still running: {}", names.join(", ")))
}

/// The error of using a terminal after [`Pty::end`].
pub(crate) fn closed() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "the terminal is closed")
}
