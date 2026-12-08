//! `<data folder>/config.json`: the settings the core and the CLI share.
//!
//! `{"autostart": true, "port": 7800, "updateCheck": true}`. A missing file, or a missing key, is
//! the default (`autostart: false`, `port: 7800`, `updateCheck: true`). A file that is not a JSON object, a key of the wrong type
//! or a port outside 1-65535 makes the whole file invalid: the CLI says so and the core refuses
//! to start; neither rewrites it. Writing changes one key and keeps every other key, including
//! ones this version does not know, through a temporary file and a rename.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

pub const CONFIG_FILE: &str = "config.json";
pub const DEFAULT_PORT: u16 = 7800;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    pub autostart: bool,
    pub port: u16,
    pub update_check: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            autostart: false,
            port: DEFAULT_PORT,
            update_check: true,
        }
    }
}

/// A setting. Its name (`name`) is what the command line uses; its key in config.json is `json_key`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Autostart,
    Port,
    UpdateCheck,
}

impl Key {
    /// Every key, by name.
    pub const ALL: [Key; 3] = [Key::Autostart, Key::Port, Key::UpdateCheck];

    pub fn name(self) -> &'static str {
        match self {
            Key::Autostart => "autostart",
            Key::Port => "port",
            Key::UpdateCheck => "update-check",
        }
    }

    /// The key in config.json.
    pub fn json_key(self) -> &'static str {
        match self {
            Key::Autostart => "autostart",
            Key::Port => "port",
            Key::UpdateCheck => "updateCheck",
        }
    }

    pub fn from_name(name: &str) -> Option<Key> {
        Key::ALL.into_iter().find(|k| k.name() == name)
    }
}

#[derive(Debug)]
pub enum ConfigError {
    /// The file exists but is not valid; the reason.
    Invalid(String),
    Read(PathBuf, io::Error),
    Write(PathBuf, io::Error),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Invalid(reason) => write!(f, "{CONFIG_FILE} is not valid: {reason}"),
            ConfigError::Read(path, e) => write!(f, "Cannot read {}: {e}", path.display()),
            ConfigError::Write(path, e) => write!(f, "Cannot write {}: {e}", path.display()),
        }
    }
}

impl std::error::Error for ConfigError {}

pub fn path(dir: &Path) -> PathBuf {
    dir.join(CONFIG_FILE)
}

/// The file's object; an empty one when there is no file.
fn read_object(dir: &Path) -> Result<Map<String, Value>, ConfigError> {
    let file = path(dir);
    let bytes = match fs::read(&file) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(e) => return Err(ConfigError::Read(file, e)),
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err(ConfigError::Invalid("it is not a JSON object".to_string())),
        Err(e) => Err(ConfigError::Invalid(e.to_string())),
    }
}

fn parse(map: &Map<String, Value>) -> Result<Config, ConfigError> {
    let mut config = Config::default();
    if let Some(v) = map.get(Key::Autostart.json_key()) {
        config.autostart = v
            .as_bool()
            .ok_or_else(|| ConfigError::Invalid("\"autostart\" must be true or false".into()))?;
    }
    if let Some(v) = map.get(Key::Port.json_key()) {
        config.port = v
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .filter(|&p| p != 0)
            .ok_or_else(|| {
                ConfigError::Invalid("\"port\" must be a number from 1 to 65535".into())
            })?;
    }
    if let Some(v) = map.get(Key::UpdateCheck.json_key()) {
        config.update_check = v
            .as_bool()
            .ok_or_else(|| ConfigError::Invalid("\"updateCheck\" must be true or false".into()))?;
    }
    Ok(config)
}

/// The settings in `dir`; the defaults when there is no file.
pub fn load(dir: &Path) -> Result<Config, ConfigError> {
    parse(&read_object(dir)?)
}

/// The JSON value `key` takes for `config`'s setting.
fn value_of(config: &Config, key: Key) -> Value {
    match key {
        Key::Autostart => Value::Bool(config.autostart),
        Key::Port => Value::from(config.port),
        Key::UpdateCheck => Value::Bool(config.update_check),
    }
}

/// Sets `key` to `config`'s value for it, keeping every other key in the file as it is. Fails,
/// without writing, when the file is not valid.
pub fn set(dir: &Path, key: Key, config: &Config) -> Result<(), ConfigError> {
    let mut map = read_object(dir)?;
    parse(&map)?;
    map.insert(key.json_key().to_string(), value_of(config, key));
    let file = path(dir);
    let mut bytes = serde_json::to_vec_pretty(&Value::Object(map))
        .map_err(|e| ConfigError::Write(file.clone(), io::Error::other(e)))?;
    bytes.push(b'\n');
    write_replacing(&file, &bytes).map_err(|e| ConfigError::Write(file, e))
}

fn write_replacing(file: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = file.with_file_name(format!("{CONFIG_FILE}.{}.tmp", std::process::id()));
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, file).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests;
