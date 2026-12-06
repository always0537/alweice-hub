//! Command-line parsing for the npm mode.

use hub_core::version;
use hub_platform::DEFAULT_PORT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    Version,
    Status,
    Start,
    Stop,
    Restart,
    Autostart(bool),
    Run,
    /// `_update-check`: started by `status`, not listed in the usage.
    UpdateCheck,
}

pub const UPDATE_CHECK_COMMAND: &str = "_update-check";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Args {
    pub command: Command,
    pub port: u16,
    pub json: bool,
}

pub fn usage() -> String {
    format!(
        "Alweice Hub {}

Usage: alweice-hub <command> [--port <n>]

  status [--json]   Is the core running, and does it start at login
  start             Start the core in the background
  stop              Stop it
  restart           Stop, then start
  autostart on|off  Start it at login, or stop doing so (does not start or stop it now)
  run               Run in the foreground (what the login item runs)
  version           Print the version
",
        version()
    )
}

const PORT_ERROR: &str = "--port needs a number from 1 to 65535";
const AUTOSTART_ERROR: &str = "autostart needs on or off";

fn parse_port(value: Option<&String>) -> Result<u16, String> {
    let value = value.ok_or(PORT_ERROR)?;
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(PORT_ERROR.to_string());
    }
    match value.parse::<u32>() {
        Ok(n) if (1..=65535).contains(&n) => Ok(n as u16),
        _ => Err(PORT_ERROR.to_string()),
    }
}

/// The error is the message to print before the usage.
pub fn parse_args(argv: &[String]) -> Result<Args, String> {
    let help = Args {
        command: Command::Help,
        port: DEFAULT_PORT,
        json: false,
    };
    let Some((name, rest)) = argv.split_first() else {
        return Ok(help);
    };
    if name == "--help" && rest.is_empty() {
        return Ok(help);
    }
    if name == UPDATE_CHECK_COMMAND {
        if let Some(a) = rest.first() {
            return Err(format!("Unexpected argument {a}"));
        }
        return Ok(Args {
            command: Command::UpdateCheck,
            ..help
        });
    }
    let mut command = match name.as_str() {
        "version" => Command::Version,
        "status" => Command::Status,
        "start" => Command::Start,
        "stop" => Command::Stop,
        "restart" => Command::Restart,
        "autostart" => Command::Autostart(false),
        "run" => Command::Run,
        _ => return Err(format!("Unknown command {name}")),
    };
    let mut autostart: Option<bool> = None;
    let mut port = DEFAULT_PORT;
    let mut json = false;
    let mut i = 0;
    while i < rest.len() {
        let a = &rest[i];
        if a == "--port" {
            i += 1;
            port = parse_port(rest.get(i))?;
        } else if a == "--json" && command == Command::Status {
            json = true;
        } else if a.starts_with('-') {
            return Err(format!("Unknown option {a} for {name}"));
        } else if matches!(command, Command::Autostart(_)) && autostart.is_none() {
            match a.as_str() {
                "on" => autostart = Some(true),
                "off" => autostart = Some(false),
                _ => return Err(AUTOSTART_ERROR.to_string()),
            }
        } else {
            return Err(format!("Unexpected argument {a}"));
        }
        i += 1;
    }
    if let Command::Autostart(_) = command {
        command = Command::Autostart(autostart.ok_or(AUTOSTART_ERROR)?);
    }
    Ok(Args {
        command,
        port,
        json,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(items: &[&str]) -> Result<Args, String> {
        let argv: Vec<String> = items.iter().map(|s| s.to_string()).collect();
        parse_args(&argv)
    }

    fn command(items: &[&str]) -> Command {
        parse(items).unwrap().command
    }

    #[test]
    fn every_command() {
        assert_eq!(command(&["version"]), Command::Version);
        assert_eq!(command(&["status"]), Command::Status);
        assert_eq!(command(&["start"]), Command::Start);
        assert_eq!(command(&["stop"]), Command::Stop);
        assert_eq!(command(&["restart"]), Command::Restart);
        assert_eq!(command(&["run"]), Command::Run);
        assert_eq!(command(&["autostart", "on"]), Command::Autostart(true));
        assert_eq!(command(&["autostart", "off"]), Command::Autostart(false));
        assert_eq!(command(&["_update-check"]), Command::UpdateCheck);
    }

    #[test]
    fn update_check_takes_nothing_and_is_hidden() {
        assert_eq!(
            parse(&["_update-check", "--port", "7801"]).unwrap_err(),
            "Unexpected argument --port"
        );
        assert!(!usage().contains("_update-check"));
    }

    #[test]
    fn help_and_empty() {
        assert_eq!(command(&[]), Command::Help);
        assert_eq!(command(&["--help"]), Command::Help);
        assert_eq!(
            parse(&["--help", "x"]).unwrap_err(),
            "Unknown command --help"
        );
    }

    #[test]
    fn port() {
        let a = parse(&["start", "--port", "7801"]).unwrap();
        assert_eq!(a.port, 7801);
        assert_eq!(parse(&["start"]).unwrap().port, DEFAULT_PORT);
        for bad in [
            &["start", "--port", "0"][..],
            &["start", "--port", "65536"],
            &["start", "--port", "abc"],
            &["start", "--port", "-1"],
            &["start", "--port", "+80"],
            &["start", "--port"],
        ] {
            assert_eq!(parse(bad).unwrap_err(), PORT_ERROR, "{bad:?}");
        }
    }

    #[test]
    fn json_only_for_status() {
        assert!(parse(&["status", "--json"]).unwrap().json);
        assert!(!parse(&["status"]).unwrap().json);
        assert_eq!(
            parse(&["start", "--json"]).unwrap_err(),
            "Unknown option --json for start"
        );
    }

    #[test]
    fn autostart_value() {
        let a = parse(&["autostart", "on", "--port", "7805"]).unwrap();
        assert_eq!(a.command, Command::Autostart(true));
        assert_eq!(a.port, 7805);
        assert_eq!(parse(&["autostart"]).unwrap_err(), AUTOSTART_ERROR);
        assert_eq!(parse(&["autostart", "maybe"]).unwrap_err(), AUTOSTART_ERROR);
        assert_eq!(
            parse(&["autostart", "on", "off"]).unwrap_err(),
            "Unexpected argument off"
        );
    }

    #[test]
    fn unknown_things() {
        assert_eq!(parse(&["install"]).unwrap_err(), "Unknown command install");
        assert_eq!(parse(&["-x"]).unwrap_err(), "Unknown command -x");
        assert_eq!(
            parse(&["stop", "--force"]).unwrap_err(),
            "Unknown option --force for stop"
        );
        assert_eq!(
            parse(&["stop", "now"]).unwrap_err(),
            "Unexpected argument now"
        );
    }

    #[test]
    fn usage_names_the_version() {
        assert!(
            usage().starts_with("Alweice Hub 0.2.0\n\nUsage: alweice-hub <command> [--port <n>]\n")
        );
    }
}
