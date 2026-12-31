use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant, SystemTime};

use hub_base::log::Log;
use hub_platform::{Platform, dir_key};
use ulid::Ulid;

use crate::autostart::Ctx;
use crate::manage::{self, Recorded};
use crate::paths;

const TERMINAL_VARIABLE: &str = "ALWEICE_HUB_TERMINAL";
const SESSION_VARIABLE: &str = "ALWEICE_HUB_SESSION";
const POLL: Duration = Duration::from_millis(100);
const EXIT_WAIT: Duration = Duration::from_secs(5);
const FAILED: u8 = 1;
const REPORT_START: &str = "alweice-hub-";
const REPORT_END: &str = ".out";
const CODE_END: &str = ".code";
const LEFT_BEHIND: Duration = Duration::from_hours(24);

const RESTART: &str = "restart";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Conversation,
    Terminal,
}

impl Place {
    fn name(self) -> &'static str {
        match self {
            Place::Conversation => "conversation",
            Place::Terminal => "terminal",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Around {
    pub hub: u32,
    pub place: Place,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outside {
    Restart,
    Update,
    Install,
    Uninstall,
}

impl Outside {
    pub fn notice(self, place: Place) -> String {
        let place = place.name();
        match self {
            Outside::Restart => format!("Restarting. This {place} ends now."),
            Outside::Update => {
                format!("Updating in the background. This {place} ends when Alweice Hub restarts.")
            }
            Outside::Install => {
                format!("Installing. This {place} ends when Alweice Hub restarts.")
            }
            Outside::Uninstall => "This page closes when Alweice Hub is removed.".to_string(),
        }
    }
}

fn place_in(variable: impl Fn(&str) -> Option<OsString>, data_dir: &Path) -> Option<Place> {
    let places = [
        (SESSION_VARIABLE, Place::Conversation),
        (TERMINAL_VARIABLE, Place::Terminal),
    ];
    places
        .into_iter()
        .find(|(name, _)| names_folder(variable(name).as_deref(), data_dir))
        .map(|(_, place)| place)
}

fn names_folder(folder: Option<&OsStr>, data_dir: &Path) -> bool {
    folder.map(Path::new).is_some_and(|folder| {
        folder.is_absolute()
            && paths::tidy(folder).is_ok_and(|folder| dir_key(&folder) == dir_key(data_dir))
    })
}

pub fn hub_around(ctx: &Ctx) -> Option<Around> {
    let place = place_in(|name| std::env::var_os(name), &ctx.data_dir)?;
    match manage::recorded(ctx) {
        Recorded::Core(core) => Some(Around {
            hub: core.pid,
            place,
        }),
        Recorded::NotRunning | Recorded::Stale => None,
    }
}

pub fn spawn_outside(ctx: &Ctx, hub: u32, exe: &Path, args: &[OsString]) -> io::Result<u32> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir());
    let removed = [TERMINAL_VARIABLE, SESSION_VARIABLE];
    if ctx.service_managed() {
        ctx.platform
            .spawn_outside_service(exe, args, &cwd, &removed, true)
    } else {
        ctx.platform.spawn_beside(hub, exe, args, &cwd, &removed)
    }
}

pub fn outside(
    ctx: &Ctx,
    outside: Option<Outside>,
    run: impl FnOnce(&Ctx) -> ExitCode,
) -> ExitCode {
    let Some((outside, around)) = outside.zip(hub_around(ctx)) else {
        return run(ctx);
    };
    match start_apart(ctx, around.hub) {
        Ok((pid, report)) => {
            println!("{}", outside.notice(around.place));
            follow(ctx, pid, &report)
        }
        Err(e) => {
            eprintln!("Could not start outside this {}: {e}", around.place.name());
            ExitCode::FAILURE
        }
    }
}

struct Report {
    output: PathBuf,
}

fn code_file(output: &Path) -> PathBuf {
    let mut name = output.as_os_str().to_os_string();
    name.push(CODE_END);
    PathBuf::from(name)
}

impl Report {
    fn create(platform: &dyn Platform) -> io::Result<Report> {
        let name = format!("{REPORT_START}{}{REPORT_END}", Ulid::new());
        let output = std::env::temp_dir().join(name);
        platform.write_private_file(&output, b"")?;
        Ok(Report { output })
    }

    fn code(&self) -> Option<u8> {
        fs::read_to_string(code_file(&self.output))
            .ok()?
            .parse()
            .ok()
    }
}

impl Drop for Report {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.output);
        let _ = fs::remove_file(code_file(&self.output));
    }
}

fn is_left_behind(name: &str, now: SystemTime) -> bool {
    name.strip_suffix(CODE_END)
        .unwrap_or(name)
        .strip_prefix(REPORT_START)
        .and_then(|name| name.strip_suffix(REPORT_END))
        .and_then(|id| Ulid::from_string(id).ok())
        .and_then(|id| now.duration_since(id.datetime()).ok())
        .is_some_and(|age| age > LEFT_BEHIND)
}

fn remove_left_behind(temp: &Path) {
    let now = SystemTime::now();
    for entry in fs::read_dir(temp).into_iter().flatten().flatten() {
        if is_left_behind(&entry.file_name().to_string_lossy(), now) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn start_apart(ctx: &Ctx, hub: u32) -> io::Result<(u32, Report)> {
    let exe = std::env::current_exe()?;
    remove_left_behind(&std::env::temp_dir());
    let report = Report::create(ctx.platform)?;
    let mut args: Vec<OsString> = vec![
        "apart".into(),
        "--output".into(),
        report.output.clone().into_os_string(),
        "--".into(),
    ];
    args.extend(std::env::args_os().skip(1));
    let pid = spawn_outside(ctx, hub, &exe, &args)?;
    Ok((pid, report))
}

fn print_new(output: &mut Option<File>) {
    let mut new = Vec::new();
    if let Some(output) = output {
        let _ = output.read_to_end(&mut new);
    }
    let mut stdout = io::stdout();
    let _ = stdout.write_all(&new).and_then(|()| stdout.flush());
}

fn follow(ctx: &Ctx, pid: u32, report: &Report) -> ExitCode {
    let started_at = ctx.platform.process_started_at(pid);
    let running = || {
        ctx.platform.is_alive(pid)
            && started_at.is_none_or(|started_at| manage::same_process(ctx, pid, started_at))
    };
    let mut output = File::open(&report.output).ok();
    loop {
        let was_running = running();
        let code = report.code();
        print_new(&mut output);
        if let Some(code) = code {
            let deadline = Instant::now() + EXIT_WAIT;
            while running() && Instant::now() < deadline {
                std::thread::sleep(POLL);
            }
            return ExitCode::from(code);
        }
        if !was_running {
            eprintln!(
                "This did not finish. Log: {}",
                paths::log_file(&ctx.data_dir).display()
            );
            return ExitCode::FAILURE;
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(feature = "test-hooks")]
fn ends_without_a_word() -> bool {
    std::env::var_os("HUB_TEST_APART_ENDS").is_some_and(|v| !v.is_empty())
}

#[cfg(not(feature = "test-hooks"))]
fn ends_without_a_word() -> bool {
    false
}

pub fn apart(ctx: &Ctx, output: &Path, args: &[OsString]) -> ExitCode {
    if ends_without_a_word() {
        return ExitCode::FAILURE;
    }
    let code = run_into(output, args).unwrap_or(FAILED);
    if code != 0 && args.first().is_some_and(|command| command == RESTART) {
        let printed = fs::read(output).unwrap_or_default();
        let printed = String::from_utf8_lossy(&printed);
        Log::new(&ctx.data_dir).error(&format!("Restart failed: {}", last_line(&printed)));
    }
    let written = ctx
        .platform
        .write_private_file(&code_file(output), code.to_string().as_bytes());
    ExitCode::from(if written.is_ok() { code } else { FAILED })
}

fn run_into(output: &Path, args: &[OsString]) -> io::Result<u8> {
    let mut output = OpenOptions::new().append(true).open(output)?;
    let (stdout, stderr) = (output.try_clone()?, output.try_clone()?);
    let status = std::env::current_exe().and_then(|exe| {
        Command::new(exe)
            .args(args)
            .env_remove(TERMINAL_VARIABLE)
            .env_remove(SESSION_VARIABLE)
            .stdin(Stdio::null())
            .stdout(stdout)
            .stderr(stderr)
            .status()
    });
    match status {
        Ok(status) => Ok(status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .unwrap_or(FAILED)),
        Err(e) => {
            writeln!(output, "{e}")?;
            Ok(FAILED)
        }
    }
}

fn last_line(printed: &str) -> &str {
    printed
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
