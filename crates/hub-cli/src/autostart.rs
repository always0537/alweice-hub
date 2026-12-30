use std::path::{Path, PathBuf};

use hub_platform::{OsNames, Platform, systemd_quote_exec};

use crate::paths;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Names {
    pub run_value: String,
    pub service: String,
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

pub struct Ctx<'a> {
    pub platform: &'a dyn Platform,
    pub data_dir: PathBuf,
    pub names: Names,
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

    pub fn os_names(&self) -> std::io::Result<OsNames> {
        Ok(OsNames {
            path_value: self.names.path_value.clone(),
            home: paths::home_dir(self.platform)?,
        })
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginState {
    On,
    Off,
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

/// Nothing at login has the shell's `HUB_DATA_DIR`.
pub fn run_value_command(data_dir: &Path) -> String {
    format!(
        "{} serve --data-dir {}",
        quoted(&paths::installed_exe(data_dir).to_string_lossy()),
        quoted(&data_dir.to_string_lossy())
    )
}

/// Windows reads `\"` as a literal quote: backslashes before the closing quote are doubled.
fn quoted(arg: &str) -> String {
    let trailing = arg.len() - arg.trim_end_matches('\\').len();
    format!("\"{arg}{}\"", "\\".repeat(trailing))
}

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
        // Windows does not run a Run value that is disabled in Task Manager's Startup tab.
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

pub fn linger_note(p: &dyn Platform) -> Option<String> {
    let user = p.current_user_name().ok()?;
    if p.linger_enabled(&user) || p.enable_linger_no_ask(&user).is_ok() {
        return None;
    }
    Some(p.linger_failed_message(&user))
}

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
        // systemd is there, but this session (over SSH or sudo) has no user bus to reach it.
        Mechanism::None if p.user_unit_exists(&ctx.names.service) => {
            Err(p.user_services_unreachable_message().to_string())
        }
        Mechanism::None => Ok(()),
    }
}

/// A session over SSH may have no user manager to reach; `loginctl` answers there.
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

pub fn linger_off_line(ctx: &Ctx) -> Option<String> {
    let user = ctx.platform.current_user_name().ok()?;
    Some(ctx.platform.linger_off_message(&user))
}

#[cfg(test)]
mod tests;
