use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use hub_agent_base::session::Variables;
use hub_platform::{KillOnDrop, find_executable, spawn_grouped_tied};
use tokio::process::{Child, Command};
use tokio::sync::Notify;
use tokio::time::{sleep, timeout};

use super::end::End;
use super::{NotStarted, NotStartedCode, Over, ScriptAnswer, ScriptRequest};

/// On Linux a process that left the group outlives it and may still hold the pipes.
const REST_OF_OUTPUT: Duration = Duration::from_secs(2);

/// On Linux the script is tied to the thread that starts it, so poll this on a Tokio worker, never
/// inside `spawn_blocking`.
pub async fn run(
    request: &ScriptRequest,
    variables: &Variables,
    search_path: Option<&OsStr>,
) -> ScriptAnswer {
    match start(request, variables, search_path).await {
        Ok((child, group)) => {
            let limit = Duration::from_secs(request.seconds);
            ScriptAnswer::Over(follow(child, group, limit).await)
        }
        Err(why) => ScriptAnswer::NotStarted(why),
    }
}

async fn start(
    request: &ScriptRequest,
    variables: &Variables,
    search_path: Option<&OsStr>,
) -> Result<(Child, KillOnDrop), NotStarted> {
    let (name, args) = match request.command.split_first() {
        Some((name, args)) => (name.clone(), args),
        None => (String::new(), &[][..]),
    };
    let (cwd, search_path) = (request.cwd.clone(), search_path.map(OsStr::to_owned));
    let looked = tokio::task::spawn_blocking(move || look(&name, &cwd, search_path));
    let program = looked.await.map_err(NotStarted::other)??;
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(&request.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    variables.give_to(&mut cmd);
    let started: io::Result<_> = spawn_grouped_tied(cmd);
    let (child, group) = started.map_err(NotStarted::other)?;
    Ok((child, KillOnDrop(group)))
}

fn look(name: &str, cwd: &str, search_path: Option<OsString>) -> Result<PathBuf, NotStarted> {
    if !Path::new(cwd).is_dir() {
        return Err(NotStarted {
            code: NotStartedCode::CwdNotFound,
            why: format!("{cwd} doesn't exist or isn't a folder."),
        });
    }
    let path = Path::new(name);
    let program = match path.is_absolute() {
        true => Some(path.to_path_buf()).filter(|path| path.is_file()),
        false => find_executable(name, search_path.as_deref()),
    };
    program.ok_or_else(|| NotStarted {
        code: NotStartedCode::CommandNotFound,
        why: format!(
            "There is no program named \"{name}\". On Windows, give its full path, or its name \
             without \".exe\"."
        ),
    })
}

async fn follow(mut child: Child, group: KillOnDrop, limit: Duration) -> Over {
    let (stdout_pipe, stderr_pipe) = (child.stdout.take(), child.stderr.take());
    let (mut stdout, mut stderr) = (End::default(), End::default());
    let is_over = Notify::new();
    let waiting = async {
        let ended = timeout(limit, child.wait()).await;
        drop(group);
        is_over.notify_one();
        ended
    };
    let reading = async {
        let both = async {
            tokio::join!(stdout.read_from(stdout_pipe), stderr.read_from(stderr_pipe));
        };
        let too_late = async {
            is_over.notified().await;
            sleep(REST_OF_OUTPUT).await;
        };
        tokio::select! {
            () = both => {}
            () = too_late => {}
        }
    };
    let (ended, ()) = tokio::join!(waiting, reading);
    Over {
        timed_out: ended.is_err(),
        code: ended.ok().and_then(|status| status.ok()?.code()),
        stdout: stdout.into_text(),
        stderr: stderr.into_text(),
    }
}
