//! `alweice-hub config list|get|set|add|remove`, and reading the settings for the other commands.
//!
//! The second exception to "the CLI only talks to the core through its API" (after
//! `password set`): settings must be readable and changeable while the core is not running
//! (the port decides where it starts, autostart whether it starts at all), so this file reads
//! and writes `config.json` itself, with `hub_core::config`, the same code the core uses, and
//! with nothing else of the core (`cargo xtask check-cli-core` checks this).

use std::path::Path;
use std::process::ExitCode;

use clap::Subcommand;
pub use hub_core::config::Config;
use hub_core::config::{self as core_config, Key};

use crate::autostart::{self, Ctx};

#[derive(Subcommand)]
pub enum ConfigCommand {
    /// Show every setting and its value
    List,
    /// Show one setting's value
    Get { name: String },
    /// Change a setting: autostart on|off, port 1-65535, update-check on|off
    Set { name: String, value: String },
    /// Add an origin to proxy-origins: config add proxy-origins https://mypc.example.ts.net
    Add { name: String, value: String },
    /// Remove an origin from proxy-origins: config remove proxy-origins https://mypc.example.ts.net
    Remove { name: String, value: String },
}

const SAVED: &str = "Saved. Run alweice-hub restart to use it.";

/// The settings, or the message to print (`config.json is not valid: ...`).
pub fn load(data_dir: &Path) -> Result<Config, String> {
    core_config::load(data_dir).map_err(|e| e.to_string())
}

fn names_list() -> String {
    Key::ALL.map(Key::name).join(", ")
}

fn key(name: &str) -> Result<Key, String> {
    Key::from_name(name)
        .ok_or_else(|| format!("Unknown setting {name}. Settings: {}.", names_list()))
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

fn value_text(config: &Config, key: Key) -> String {
    match key {
        Key::Autostart => on_off(config.autostart).to_string(),
        Key::Port => config.port.to_string(),
        Key::UpdateCheck => on_off(config.update_check).to_string(),
        Key::ProxyOrigins => config
            .proxy_origins
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(","),
    }
}

/// What `config get` prints: the value and a line end; for proxy-origins one address per line,
/// nothing at all when there is none.
pub fn get_text(config: &Config, key: Key) -> String {
    match key {
        Key::ProxyOrigins => config
            .proxy_origins
            .iter()
            .map(|o| format!("{o}\n"))
            .collect(),
        _ => format!("{}\n", value_text(config, key)),
    }
}

/// `<name>=<value>` lines, sorted by name.
pub fn list_text(config: &Config) -> String {
    let mut keys = Key::ALL.to_vec();
    keys.sort_by_key(|k| k.name());
    keys.iter()
        .map(|&k| format!("{}={}\n", k.name(), value_text(config, k)))
        .collect()
}

/// The value `set` would store, or the message to print.
pub fn parse_value(key: Key, raw: &str) -> Result<Config, String> {
    let mut changed = Config::default();
    match key {
        Key::Autostart => {
            changed.autostart = match raw {
                "on" => true,
                "off" => false,
                _ => return Err("autostart must be on or off.".to_string()),
            }
        }
        Key::Port => {
            changed.port = raw
                .parse::<u16>()
                .ok()
                .filter(|&p| p != 0)
                .ok_or_else(|| "port must be 1-65535.".to_string())?;
        }
        Key::UpdateCheck => {
            changed.update_check = match raw {
                "on" => true,
                "off" => false,
                _ => return Err("update-check must be on or off.".to_string()),
            }
        }
        Key::ProxyOrigins => {
            return Err(
                "Use alweice-hub config add proxy-origins <origin> or config remove proxy-origins <origin>."
                    .to_string(),
            );
        }
    }
    Ok(changed)
}

fn fail(message: impl std::fmt::Display) -> ExitCode {
    eprintln!("{message}");
    ExitCode::FAILURE
}

pub fn run(ctx: &Ctx, command: ConfigCommand) -> ExitCode {
    match command {
        ConfigCommand::List => match load(&ctx.data_dir) {
            Ok(config) => {
                print!("{}", list_text(&config));
                ExitCode::SUCCESS
            }
            Err(message) => fail(message),
        },
        ConfigCommand::Get { name } => {
            let key = match key(&name) {
                Ok(k) => k,
                Err(message) => return fail(message),
            };
            match load(&ctx.data_dir) {
                Ok(config) => {
                    print!("{}", get_text(&config, key));
                    ExitCode::SUCCESS
                }
                Err(message) => fail(message),
            }
        }
        ConfigCommand::Set { name, value } => print_lines(set(ctx, &name, &value)),
        ConfigCommand::Add { name, value } => print_lines(change_list(ctx, &name, &value, true)),
        ConfigCommand::Remove { name, value } => {
            print_lines(change_list(ctx, &name, &value, false))
        }
    }
}

fn print_lines(result: Result<Vec<String>, String>) -> ExitCode {
    match result {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        Err(message) => fail(message),
    }
}

/// `config add` (`add`) or `config remove`: the lines to print, or the message for a failure
/// (nothing changed then). Only proxy-origins is a list.
pub fn change_list(ctx: &Ctx, name: &str, raw: &str, add: bool) -> Result<Vec<String>, String> {
    if key(name)? != Key::ProxyOrigins {
        return Err(
            "Only proxy-origins has a list of values; use alweice-hub config set <name> <value>."
                .to_string(),
        );
    }
    ctx.platform
        .create_private_dir(&ctx.data_dir)
        .map_err(|e| {
            format!(
                "Cannot create the data folder {}: {e}",
                ctx.data_dir.display()
            )
        })?;
    let mut config = load(&ctx.data_dir)?;
    let origin = core_config::ProxyOrigin::parse(raw).map_err(|e| e.message(raw))?;
    let listed = config.proxy_origins.contains(&origin);
    let done = if add {
        if listed {
            return Err(format!("{origin} is already in proxy-origins."));
        }
        config.proxy_origins.push(origin.clone());
        format!("Added {origin}.")
    } else {
        if !listed {
            return Err(format!("{origin} is not in proxy-origins."));
        }
        // A hand-edited file may list it more than once: all of them go.
        config.proxy_origins.retain(|o| *o != origin);
        format!("Removed {origin}.")
    };
    core_config::set(&ctx.data_dir, Key::ProxyOrigins, &config).map_err(|e| e.to_string())?;
    Ok(vec![done, SAVED.to_string()])
}

/// `config set`: the lines to print, or the message for a failure (nothing changed then).
pub fn set(ctx: &Ctx, name: &str, raw: &str) -> Result<Vec<String>, String> {
    let key = key(name)?;
    let wanted = parse_value(key, raw)?;
    let mut config = load(&ctx.data_dir)?;
    let login_was_on = key == Key::Autostart && autostart::state(ctx).is_on();
    let mut lines = Vec::new();
    match key {
        Key::Port => {
            config.port = wanted.port;
            lines.push(SAVED.to_string());
        }
        Key::UpdateCheck => {
            config.update_check = wanted.update_check;
            lines.push(SAVED.to_string());
        }
        // Login start first, the setting only once that worked.
        Key::Autostart if wanted.autostart => {
            let note = autostart::register(ctx)?;
            config.autostart = true;
            lines.push("Alweice Hub will start at login.".to_string());
            lines.extend(note);
        }
        Key::Autostart => {
            autostart::unregister(ctx)?;
            config.autostart = false;
            lines.push("Alweice Hub will not start at login.".to_string());
        }
        // The list changes only through `add` and `remove`.
        Key::ProxyOrigins => unreachable!("parse_value refuses proxy-origins"),
    }
    let saved = ctx
        .platform
        .create_private_dir(&ctx.data_dir)
        .map_err(|e| {
            format!(
                "Cannot create the data folder {}: {e}",
                ctx.data_dir.display()
            )
        })
        .and_then(|()| core_config::set(&ctx.data_dir, key, &config).map_err(|e| e.to_string()));
    if let Err(message) = saved {
        // Put login start back the way it was (best effort), so it does not disagree with the
        // setting that could not be saved.
        if key == Key::Autostart && config.autostart != login_was_on {
            let _ = if login_was_on {
                autostart::register(ctx).map(|_| ())
            } else {
                autostart::unregister(ctx)
            };
        }
        return Err(message);
    }
    Ok(lines)
}

#[cfg(test)]
mod tests;
