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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellInfo {
    pub id: &'static str,
    pub name: String,
}

#[derive(Debug, Clone, Copy)]
pub struct Open<'a> {
    pub shell: &'a str,
    pub cwd: &'a Path,
    pub cols: u16,
    pub rows: u16,
    pub env: &'a [(&'a str, &'a OsStr)],
}

pub struct Opened {
    pub pty: Arc<dyn Pty>,
    /// Its end does not tell that the shell has exited: on Windows it stays open until
    /// [`Pty::end`], which still prints, and on Linux while a program in the background runs.
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub pid: u32,
    pub name: String,
}

pub trait PtyHost: Send + Sync {
    fn shells(&self) -> Vec<ShellInfo>;
    fn open(&self, o: &Open) -> io::Result<Opened>;
}

pub trait Pty: Send + Sync {
    fn resize(&self, cols: u16, rows: u16) -> io::Result<()>;
    fn programs(&self) -> io::Result<Vec<Program>>;
    fn end(&self) -> io::Result<()>;
    fn wait(&self) -> io::Result<()>;
}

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

pub(crate) fn check_size(cols: u16, rows: u16) -> io::Result<()> {
    // Windows counts cells in an `i16`.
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

pub(crate) fn no_such_shell(id: &str) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, format!("no shell {id:?}"))
}

pub(crate) fn still_running(programs: &[Program]) -> io::Error {
    let names: Vec<&str> = programs.iter().map(|p| p.name.as_str()).collect();
    io::Error::other(format!("still running: {}", names.join(", ")))
}

pub(crate) fn closed() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "the terminal is closed")
}
