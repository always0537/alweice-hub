use std::ffi::OsStr;
use std::path::Path;
use std::time::Duration;

use hub_agent_base::session::Variables;
use hub_platform::script::{self, Leftovers, Script, run_script};

use super::{NotStarted, NotStartedCode, Over, ScriptAnswer, ScriptRequest};

/// On Linux the script is tied to the thread that starts it, so poll this on a Tokio worker, never
/// inside `spawn_blocking`.
pub async fn run(
    request: &ScriptRequest,
    variables: &Variables,
    search_path: Option<&OsStr>,
) -> ScriptAnswer {
    let script = Script {
        command: &request.command,
        cwd: Path::new(&request.cwd),
        limit: Duration::from_secs(request.seconds),
        leftovers: Leftovers::End,
    };
    match run_script(script, search_path, |cmd| variables.give_to(cmd)).await {
        Ok(ended) => ScriptAnswer::Over(ended.into()),
        Err(why) => ScriptAnswer::NotStarted(why.into()),
    }
}

impl From<script::Ended> for Over {
    fn from(ended: script::Ended) -> Over {
        Over {
            code: ended.code,
            stdout: ended.stdout,
            stderr: ended.stderr,
            timed_out: ended.timed_out,
        }
    }
}

impl From<Over> for script::Ended {
    fn from(over: Over) -> script::Ended {
        script::Ended {
            timed_out: over.timed_out,
            code: over.code,
            stdout: over.stdout,
            stderr: over.stderr,
        }
    }
}

impl From<script::NotStarted> for NotStarted {
    fn from(not_started: script::NotStarted) -> NotStarted {
        let (code, why) = match not_started {
            script::NotStarted::NoFolder(why) => (NotStartedCode::CwdNotFound, why),
            script::NotStarted::NoProgram(why) => (NotStartedCode::CommandNotFound, why),
            script::NotStarted::Other(why) => (NotStartedCode::Other, why),
        };
        NotStarted { code, why }
    }
}
