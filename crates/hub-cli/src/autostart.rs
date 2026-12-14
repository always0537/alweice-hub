//! Login start: registering, removing and reading the item that starts the core when the user
//! logs in (a Run value on Windows, a systemd user service on Linux, nothing where there is
//! neither). Which one exists is the platform's answer; this file only decides what to write.

use std::path::{Path, PathBuf};

use hub_platform::{OsNames, Platform, systemd_quote_exec};

use crate::paths;

/// The names of the login start item. Test builds never carry the product's names (`HUB_TEST_*`
/// can only pick another test name), so a test cannot touch the real ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Names {
    pub run_value: String,
    pub service: String,
    /// Windows: the value under `HKCUnvironment` that holds the user's PATH.
    pub path_value: String,
}

#[cfg(not(feature = "test-hooks"))]
pub fn names() -> Names {
    Names {
        run_value: "AlweiceHub".to_string(),
        service: "alweice-hub".to_string(),
        path_value: "Path".to_string(),
    }
}

#[cfg(feature = "test-hooks")]
pub const TEST_RUN_VALUE: &str = "AlweiceHubTest";
#[cfg(feature = "test-hooks")]
pub const TEST_SERVICE: &str = "alweice-hub-test";
#[cfg(feature = "test-hooks")]
pub const TEST_PATH_VALUE: &str = "AlweiceHubTestPath";

/// `HUB_TEST_RUN_VALUE`, `HUB_TEST_SERVICE_NAME` and `HUB_TEST_PATH_VALUE` when they start with the test names,
/// otherwise the test names themselves.
#[cfg(feature = "test-hooks")]
pub fn names() -> Names {
    let pick = |var: &str, default: &str| {
        std::env::var(var)
            .ok()
            .filter(|v| v.starts_with(default))
            .unwrap_or_else(|| default.to_string())
    };
    Names {
        run_value: pick("HUB_TEST_RUN_VALUE", TEST_RUN_VALUE),
        service: pick("HUB_TEST_SERVICE_NAME", TEST_SERVICE),
        path_value: pick("HUB_TEST_PATH_VALUE", TEST_PATH_VALUE),
    }
}

/// What the commands need to know about where they run.
pub struct Ctx<'a> {
    pub platform: &'a dyn Platform,
    pub data_dir: PathBuf,
    pub names: Names,
    /// `HUB_TEST_NO_SYSTEMD`: act as if there were no systemd user manager.
    pub no_systemd: bool,
}

impl<'a> Ctx<'a> {
    pub fn new(platform: &'a dyn Platform, data_dir: PathBuf) -> Ctx<'a> {
        Ctx {
            platform,
            data_dir,
            names: names(),
            no_systemd: no_systemd_hook(),
        }
    }

    /// Where the user's PATH lives: the PATH value name and the home folder (`HUB_TEST_HOME` in
    /// test builds).
    pub fn os_names(&self) -> std::io::Result<OsNames> {
        Ok(OsNames {
            path_value: self.names.path_value.clone(),
            home: paths::home_dir(self.platform)?,
        })
    }

    /// Whether a systemd user manager is there to use.
    pub fn user_services(&self) -> bool {
        !self.no_systemd && self.platform.user_services_available()
    }

    pub fn mechanism(&self) -> Mechanism {
        if self.platform.has_run_values() {
            Mechanism::RunValue
        } else if self.user_services() {
            Mechanism::UserService
        } else {
            Mechanism::None
        }
    }

    /// The core is run by the user service: its unit file exists and systemd is there.
    pub fn service_managed(&self) -> bool {
        self.mechanism() == Mechanism::UserService
            && self.platform.user_unit_exists(&self.names.service)
    }
}

#[cfg(feature = "test-hooks")]
fn no_systemd_hook() -> bool {
    std::env::var_os("HUB_TEST_NO_SYSTEMD").is_some_and(|v| !v.is_empty())
}

#[cfg(not(feature = "test-hooks"))]
fn no_systemd_hook() -> bool {
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mechanism {
    RunValue,
    UserService,
    None,
}

/// Whether the system starts the core at login, as the system itself has it registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginState {
    On,
    Off,
    /// The Run value is there but the user turned it off in Task Manager.
    DisabledInTaskManager,
    NotAvailable,
}

impl LoginState {
    pub fn is_on(self) -> bool {
        self == LoginState::On
    }

    pub fn text(self) -> &'static str {
        match self {
            LoginState::On => "on",
            LoginState::Off => "off",
            LoginState::DisabledInTaskManager => "off (disabled in Task Manager)",
            LoginState::NotAvailable => "not available on this machine",
        }
    }
}

/// `"<folder>\bin\alweice-hub.exe" serve --data-dir "<folder>"`: the folder is written out
/// because nothing at login has the shell's `HUB_DATA_DIR`; the port is not, so the core takes
/// it from `config.json`.
pub fn run_value_command(data_dir: &Path) -> String {
    format!(
        "{} serve --data-dir {}",
        quoted(&paths::installed_exe(data_dir).to_string_lossy()),
        quoted(&data_dir.to_string_lossy())
    )
}

/// `arg` in double quotes as Windows splits a command line: backslashes right before the
/// closing quote are doubled, or `"E:\"` would end in a literal quote. (Paths there cannot
/// contain `"`.)
fn quoted(arg: &str) -> String {
    let trailing = arg.len() - arg.trim_end_matches('\\').len();
    format!("\"{arg}{}\"", "\\".repeat(trailing))
}

/// The user unit. Exit code 3 means "starting again would fail the same way".
pub fn unit_contents(data_dir: &Path) -> String {
    let exe = systemd_quote_exec(&paths::installed_exe(data_dir).to_string_lossy());
    let dir = systemd_quote_exec(&data_dir.to_string_lossy());
    format!(
        "[Unit]\n\
         Description=Alweice Hub\n\
         \n\
         [Service]\n\
         ExecStart={exe} serve --data-dir {dir}\n\
         Restart=on-failure\n\
         RestartPreventExitStatus=3\n\
         TimeoutStopSec=5\n\
         StandardOutput=null\n\
         StandardError=null\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n"
    )
}

pub fn state(ctx: &Ctx) -> LoginState {
    let p = ctx.platform;
    match ctx.mechanism() {
        Mechanism::RunValue => {
            let name = &ctx.names.run_value;
            let bin = paths::bin_dir(&ctx.data_dir)
                .to_string_lossy()
                .to_lowercase();
            let ours =
                matches!(p.run_value_get(name), Ok(Some(cmd)) if cmd.to_lowercase().contains(&bin));
            if !ours {
                LoginState::Off
            } else if p.run_value_disabled_in_task_manager(name) {
                LoginState::DisabledInTaskManager
            } else {
                LoginState::On
            }
        }
        Mechanism::UserService => {
            if p.user_unit_enabled(&ctx.names.service) {
                LoginState::On
            } else {
                LoginState::Off
            }
        }
        Mechanism::None => LoginState::NotAvailable,
    }
}

/// Registers login start. `Ok` carries a note to print after the success line (linger could
/// not be turned on); `Err` is the message to print, with nothing changed.
pub fn register(ctx: &Ctx) -> Result<Option<String>, String> {
    let p = ctx.platform;
    let exe = paths::installed_exe(&ctx.data_dir);
    if !exe.is_file() {
        return Err(format!(
            "Install Alweice Hub first: {} does not exist.",
            exe.display()
        ));
    }
    match ctx.mechanism() {
        // The user asked for it: also undo "disabled" in Task Manager's Startup tab, or the
        // Run value would be there and still not run.
        Mechanism::RunValue => p
            .run_value_set(&ctx.names.run_value, &run_value_command(&ctx.data_dir))
            .and_then(|()| p.run_value_enable_in_task_manager(&ctx.names.run_value))
            .map(|()| None)
            .map_err(|e| format!("Could not register login start: {e}")),
        Mechanism::UserService => {
            if ctx.data_dir.to_string_lossy().contains('$') {
                return Err(p.dollar_in_path_message().to_string());
            }
            let service = &ctx.names.service;
            if !p.user_unit_exists(service) {
                p.write_user_unit(service, &unit_contents(&ctx.data_dir))
                    .map_err(|e| format!("Could not write the user service: {e}"))?;
            }
            p.enable_user_unit(service)
                .map_err(|e| format!("Could not enable the user service: {e}"))?;
            Ok(linger_note(p))
        }
        Mechanism::None => Err(p.no_user_services_message().to_string()),
    }
}

/// Tries to turn linger on; the note to print when that did not work.
pub fn linger_note(p: &dyn Platform) -> Option<String> {
    let user = p.current_user_name().ok()?;
    if p.linger_enabled(&user) || p.enable_linger_no_ask(&user).is_ok() {
        return None;
    }
    Some(p.linger_failed_message(&user))
}

/// Removes login start; an item that is not there counts as removed. Never touches linger.
pub fn unregister(ctx: &Ctx) -> Result<(), String> {
    let p = ctx.platform;
    match ctx.mechanism() {
        Mechanism::RunValue => p
            .run_value_remove(&ctx.names.run_value)
            .map_err(|e| format!("Could not remove login start: {e}")),
        Mechanism::UserService => {
            let service = &ctx.names.service;
            if !p.user_unit_exists(service) {
                return Ok(());
            }
            p.disable_user_unit(service)
                .map_err(|e| format!("Could not disable the user service: {e}"))
        }
        // A unit file is only written where systemd was there: it is, but this session cannot
        // reach it (no user bus over this SSH or sudo), so nothing could be turned off.
        Mechanism::None if p.user_unit_exists(&ctx.names.service) => {
            Err(p.user_services_unreachable_message().to_string())
        }
        Mechanism::None => Ok(()),
    }
}

/// Linux: whether linger is on for this user; `None` on Windows and without systemd. Without a
/// user manager to reach (a session without one, as over SSH), `loginctl` is asked instead.
pub fn linger(ctx: &Ctx) -> Option<bool> {
    let p = ctx.platform;
    match ctx.mechanism() {
        Mechanism::RunValue => None,
        Mechanism::UserService => {
            let user = p.current_user_name().ok()?;
            Some(p.linger_enabled(&user))
        }
        Mechanism::None => {
            let user = p.current_user_name().ok()?;
            p.linger_without_user_bus(&user)
        }
    }
}

/// The `status` line for login start on and linger off.
pub fn linger_off_line(ctx: &Ctx) -> Option<String> {
    let user = ctx.platform.current_user_name().ok()?;
    Some(ctx.platform.linger_off_message(&user))
}

#[cfg(test)]
mod tests;
