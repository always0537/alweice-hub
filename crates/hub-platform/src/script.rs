use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::AsyncRead;
use tokio::process::{Child, Command};
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::{ProcessGroup, find_executable, os, spawn_grouped_tied};

mod end;
#[cfg(test)]
mod tests;

use end::End;

/// On Linux a process that left the group outlives it and may still hold the pipes.
const REST_OF_OUTPUT: Duration = Duration::from_secs(2);

pub struct Script<'a> {
    pub command: &'a [String],
    pub cwd: &'a Path,
    pub limit: Duration,
    pub leftovers: Leftovers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leftovers {
    End,
    Keep,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ended {
    pub timed_out: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotStarted {
    NoFolder(String),
    NoProgram(String),
    Other(String),
}

impl NotStarted {
    fn other(why: impl ToString) -> NotStarted {
        NotStarted::Other(why.to_string())
    }
}

fn last_line(text: &str) -> Option<String> {
    let mut lines = text.lines().rev().map(str::trim);
    lines.find(|line| !line.is_empty()).map(str::to_string)
}

impl Ended {
    pub fn failure(&self, limit: Duration) -> Option<String> {
        if self.timed_out {
            let minutes = match limit.as_secs() / 60 {
                1 => "1 minute".to_string(),
                minutes => format!("{minutes} minutes"),
            };
            return Some(format!("It ran longer than {minutes}."));
        }
        if self.code == Some(0) {
            return None;
        }
        let said = last_line(&self.stderr).or_else(|| last_line(&self.stdout));
        Some(said.unwrap_or_else(|| match self.code {
            Some(code) => format!("It ended with code {code}."),
            None => "It ended without a code.".to_string(),
        }))
    }
}

pub fn find_program(name: &str, search_path: Option<&OsStr>) -> Result<PathBuf, NotStarted> {
    let program = located(name, search_path)?;
    if os::can_be_started(&program) {
        return Ok(program);
    }
    let (file, starter) = (program.display(), os::SCRIPT_STARTER);
    Err(NotStarted::NoProgram(format!(
        "{file} can't be started by itself. Start it with its program, for example: {starter} {file}"
    )))
}

fn located(name: &str, search_path: Option<&OsStr>) -> Result<PathBuf, NotStarted> {
    let path = Path::new(name);
    let program = match path.is_absolute() {
        true => Some(path.to_path_buf()).filter(|path| path.is_file()),
        false => find_executable(name, search_path),
    };
    program.ok_or_else(|| {
        NotStarted::NoProgram(format!(
            "There is no program named \"{name}\". On Windows, give its full path, or its name \
             without \".exe\"."
        ))
    })
}

/// On Linux the script is tied to the thread that starts it, so poll this on a Tokio worker, never
/// inside `spawn_blocking`.
pub async fn run_script(
    script: Script<'_>,
    search_path: Option<&OsStr>,
    prepare: impl FnOnce(&mut Command),
) -> Result<Ended, NotStarted> {
    let (name, args) = match script.command.split_first() {
        Some((name, args)) => (name.clone(), args),
        None => (String::new(), &[][..]),
    };
    let (cwd, search_path) = (script.cwd.to_path_buf(), search_path.map(OsStr::to_owned));
    let looked = tokio::task::spawn_blocking(move || look(&name, &cwd, search_path));
    let program = looked.await.map_err(NotStarted::other)??;
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(script.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    prepare(&mut cmd);
    let (child, group) = spawn_grouped_tied(cmd).map_err(NotStarted::other)?;
    let group = EndsOnDrop(Some(group));
    Ok(follow(child, group, script.limit, script.leftovers).await)
}

fn look(name: &str, cwd: &Path, search_path: Option<OsString>) -> Result<PathBuf, NotStarted> {
    if !cwd.is_dir() {
        let cwd = cwd.display();
        let why = format!("{cwd} doesn't exist or isn't a folder.");
        return Err(NotStarted::NoFolder(why));
    }
    located(name, search_path.as_deref())
}

struct EndsOnDrop(Option<ProcessGroup>);

impl EndsOnDrop {
    fn release(mut self) {
        if let Some(group) = self.0.take() {
            group.release();
        }
    }
}

impl Drop for EndsOnDrop {
    fn drop(&mut self) {
        if let Some(group) = &self.0 {
            group.kill();
        }
    }
}

#[derive(Default)]
struct Output(Arc<Mutex<End>>);

impl Output {
    fn read_in<P>(&self, readers: &mut JoinSet<()>, pipe: Option<P>)
    where
        P: AsyncRead + Unpin + Send + 'static,
    {
        let end = Arc::clone(&self.0);
        readers.spawn(async move { End::read_from(&end, pipe).await });
    }

    fn text(&self) -> String {
        let mut end = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *end).into_text()
    }
}

async fn follow(
    mut child: Child,
    group: EndsOnDrop,
    limit: Duration,
    leftovers: Leftovers,
) -> Ended {
    let (stdout, stderr) = (Output::default(), Output::default());
    let mut readers = JoinSet::new();
    stdout.read_in(&mut readers, child.stdout.take());
    stderr.read_in(&mut readers, child.stderr.take());
    let ended = timeout(limit, child.wait()).await;
    let succeeded = matches!(&ended, Ok(Ok(status)) if status.success());
    match leftovers {
        Leftovers::Keep if succeeded => group.release(),
        Leftovers::Keep | Leftovers::End => drop(group),
    }
    let all_read = async { while readers.join_next().await.is_some() {} };
    let _ = timeout(REST_OF_OUTPUT, all_read).await;
    if leftovers == Leftovers::Keep {
        readers.detach_all();
    }
    Ended {
        timed_out: ended.is_err(),
        code: ended.ok().and_then(|status| status.ok()?.code()),
        stdout: stdout.text(),
        stderr: stderr.text(),
    }
}
