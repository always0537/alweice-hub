//! The desktop app's command line (I9) and the intent it carries. A second copy forwards its
//! whole argv to the first, which reads the intent with the same rules.

use std::time::SystemTime;

use hub_core::time::parse_time;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Intent {
    /// No flag: open fully, or show the window of the copy already running.
    #[default]
    Normal,
    Background,
    Resume,
    Quit,
    /// Like `Quit`, but `desktop.json` keeps `pid` (the installer reads it).
    QuitForUpdate,
}

impl Intent {
    pub fn name(self) -> &'static str {
        match self {
            Intent::Normal => "normal",
            Intent::Background => "background",
            Intent::Resume => "resume",
            Intent::Quit => "quit",
            Intent::QuitForUpdate => "quit-for-update",
        }
    }

    pub fn is_quit(self) -> bool {
        matches!(self, Intent::Quit | Intent::QuitForUpdate)
    }

    /// Higher wins when several flags appear.
    fn rank(self) -> u8 {
        match self {
            Intent::Normal => 0,
            Intent::Resume => 1,
            Intent::Background => 2,
            Intent::Quit => 3,
            Intent::QuitForUpdate => 4,
        }
    }
}

/// `--after-pid <pid>:<startedAt>`: the copy the watchdog replaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AfterPid {
    pub pid: u32,
    pub started_at: String,
}

impl AfterPid {
    pub fn started(&self) -> Option<SystemTime> {
        parse_time(&self.started_at)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub intent: Intent,
    pub port: Option<u16>,
    pub after_pid: Option<AfterPid>,
    pub hang_restarts: u32,
    /// Arguments that were not understood; they are logged and otherwise ignored.
    pub ignored: Vec<String>,
}

/// The value is split at the first `:`, because the time itself contains colons.
pub fn parse_after_pid(value: &str) -> Option<AfterPid> {
    let (pid, started_at) = value.split_once(':')?;
    let pid = pid.parse::<u32>().ok().filter(|p| *p != 0)?;
    parse_time(started_at)?;
    Some(AfterPid {
        pid,
        started_at: started_at.to_string(),
    })
}

fn parse_port(value: &str) -> Option<u16> {
    value.parse::<u16>().ok().filter(|p| *p != 0)
}

/// Parses the arguments after the program name. Never fails: anything not understood lands in
/// `ignored`, so a bad argument cannot keep the app from starting.
pub fn parse(args: &[String]) -> Launch {
    let mut launch = Launch::default();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        let flag_intent = match arg {
            "--background" => Some(Intent::Background),
            "--resume" => Some(Intent::Resume),
            "--quit" => Some(Intent::Quit),
            "--quit-for-update" => Some(Intent::QuitForUpdate),
            _ => None,
        };
        if let Some(intent) = flag_intent {
            if intent.rank() > launch.intent.rank() {
                launch.intent = intent;
            }
            i += 1;
            continue;
        }
        if matches!(arg, "--port" | "--after-pid" | "--hang-restarts") {
            let Some(value) = args.get(i + 1) else {
                launch.ignored.push(arg.to_string());
                break;
            };
            let understood = match arg {
                "--port" => parse_port(value).map(|p| launch.port = Some(p)),
                "--after-pid" => parse_after_pid(value).map(|a| launch.after_pid = Some(a)),
                _ => value.parse::<u32>().ok().map(|n| launch.hang_restarts = n),
            };
            if understood.is_none() {
                launch.ignored.push(arg.to_string());
                launch.ignored.push(value.clone());
            }
            i += 2;
            continue;
        }
        launch.ignored.push(arg.to_string());
        i += 1;
    }
    launch
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(items: &[&str]) -> Launch {
        let args: Vec<String> = items.iter().map(|s| s.to_string()).collect();
        parse(&args)
    }

    #[test]
    fn no_arguments_is_normal() {
        assert_eq!(p(&[]), Launch::default());
        assert_eq!(p(&[]).intent, Intent::Normal);
    }

    #[test]
    fn each_flag() {
        assert_eq!(p(&["--background"]).intent, Intent::Background);
        assert_eq!(p(&["--resume"]).intent, Intent::Resume);
        assert_eq!(p(&["--quit"]).intent, Intent::Quit);
        assert_eq!(p(&["--quit-for-update"]).intent, Intent::QuitForUpdate);
        assert_eq!(p(&["--port", "7812"]).port, Some(7812));
        assert_eq!(p(&["--hang-restarts", "2"]).hang_restarts, 2);
    }

    #[test]
    fn priority_whatever_the_order() {
        let all = ["--resume", "--quit-for-update", "--background", "--quit"];
        assert_eq!(p(&all).intent, Intent::QuitForUpdate);
        assert_eq!(p(&["--background", "--quit"]).intent, Intent::Quit);
        assert_eq!(p(&["--quit", "--background"]).intent, Intent::Quit);
        assert_eq!(p(&["--resume", "--background"]).intent, Intent::Background);
        assert_eq!(p(&["--background", "--resume"]).intent, Intent::Background);
        assert_eq!(p(&["--resume"]).intent, Intent::Resume);
    }

    #[test]
    fn unknown_arguments_are_ignored() {
        let l = p(&["--nope", "--background", "x"]);
        assert_eq!(l.intent, Intent::Background);
        assert_eq!(l.ignored, ["--nope", "x"]);
    }

    #[test]
    fn after_pid_splits_at_the_first_colon() {
        let l = p(&["--after-pid", "42:2026-12-20T08:00:00.000Z"]);
        assert_eq!(
            l.after_pid,
            Some(AfterPid {
                pid: 42,
                started_at: "2026-12-20T08:00:00.000Z".to_string()
            })
        );
        assert!(l.ignored.is_empty());
        assert!(l.after_pid.unwrap().started().is_some());
    }

    #[test]
    fn bad_after_pid_is_ignored() {
        for bad in [
            "42",
            "x:2026-12-20T08:00:00.000Z",
            "0:2026-12-20T08:00:00.000Z",
            "42:yesterday",
            ":",
        ] {
            let l = p(&["--after-pid", bad, "--background"]);
            assert_eq!(l.after_pid, None, "{bad}");
            assert_eq!(l.intent, Intent::Background, "{bad}");
            assert_eq!(l.ignored, ["--after-pid", bad], "{bad}");
        }
    }

    #[test]
    fn bad_values_are_ignored() {
        let l = p(&["--port", "0", "--hang-restarts", "x", "--port"]);
        assert_eq!(l.port, None);
        assert_eq!(l.hang_restarts, 0);
        assert_eq!(l.ignored, ["--port", "0", "--hang-restarts", "x", "--port"]);
        assert_eq!(p(&["--port", "70000"]).port, None);
    }

    #[test]
    fn watchdog_restart_line() {
        let l = p(&[
            "--resume",
            "--after-pid",
            "5151:2026-12-20T08:00:00.000Z",
            "--hang-restarts",
            "3",
            "--port",
            "7813",
        ]);
        assert_eq!(l.intent, Intent::Resume);
        assert_eq!(l.after_pid.unwrap().pid, 5151);
        assert_eq!(l.hang_restarts, 3);
        assert_eq!(l.port, Some(7813));
        assert!(l.ignored.is_empty());
    }

    #[test]
    fn intent_names() {
        assert_eq!(Intent::QuitForUpdate.name(), "quit-for-update");
        assert!(Intent::Quit.is_quit());
        assert!(!Intent::Resume.is_quit());
    }
}
