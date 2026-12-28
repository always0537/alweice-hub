//! `<data folder>/config.json`: the settings the core and the CLI share.
//!
//! `{"autostart": true, "port": 7800, "updateCheck": true, "proxyOrigins":
//! ["https://mypc.example.ts.net", "http://192.168.1.103:8080"]}`. A missing file, or a missing
//! key, is the default (`autostart: false`, `port: 7800`, `updateCheck: true`, no proxy origins).
//! A file that is not a JSON object, a key of the wrong type, a port outside 1-65535, or a
//! `proxyOrigins` that is not a list of strings or has one address that does not parse (see
//! [`ProxyOrigin::parse`]) makes the whole file invalid: the CLI says so and the core refuses
//! to start; neither rewrites it. Proxy origins are stored in their normal form. Writing changes
//! one key and keeps every other key, including ones this version does not know, through a
//! temporary file and a rename.

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Map, Value};

use crate::clock::Clock;

pub const CONFIG_FILE: &str = "config.json";
pub const DEFAULT_PORT: u16 = 7800;

/// What every part of the core reads of how this run was started.
#[derive(Clone)]
pub struct CoreConfig {
    /// The home folder agents' folders are under; `None` when it cannot be found.
    pub home: Option<PathBuf>,
    pub data_dir: PathBuf,
    pub clock: Arc<dyn Clock>,
    /// This run's CLI token (the content of the `token` file).
    pub token: String,
    /// The `proxy-origins` setting, read at start; it does not change while the core runs.
    pub proxy_origins: Vec<ProxyOrigin>,
    /// The program ssh runs to ask for a password.
    pub askpass_exe: PathBuf,
    /// What this computer is called to an agent on another one.
    pub computer_name: String,
    /// Replaces PATH when looking for agent CLIs; `None` uses the real PATH.
    pub search_path: Option<OsString>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub autostart: bool,
    pub port: u16,
    pub update_check: bool,
    /// The addresses of the user's own reverse proxies in front of the core; see `guard`.
    pub proxy_origins: Vec<ProxyOrigin>,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            autostart: false,
            port: DEFAULT_PORT,
            update_check: true,
            proxy_origins: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Http,
    Https,
}

impl Scheme {
    fn name(self) -> &'static str {
        match self {
            Scheme::Http => "http",
            Scheme::Https => "https",
        }
    }

    pub fn default_port(self) -> u16 {
        match self {
            Scheme::Http => 80,
            Scheme::Https => 443,
        }
    }
}

/// A proxy origin, `<scheme>://<host>[:<port>]`, in its normal form: the host in lower case,
/// the port always filled in. Only [`ProxyOrigin::parse`] makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyOrigin {
    scheme: Scheme,
    host: String,
    port: u16,
}

/// Why an address is not a valid proxy origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OriginError {
    NoScheme,
    BadScheme,
    HasPath,
    Ipv6,
    Wildcard,
    BadHost,
    BadPort,
}

impl OriginError {
    /// The message for the user; `raw` is the address as they gave it.
    pub fn message(self, raw: &str) -> String {
        match self {
            OriginError::NoScheme => format!(
                "\"{raw}\" needs http:// or https:// in front, such as https://mypc.example.ts.net."
            ),
            OriginError::BadScheme => format!("\"{raw}\" must start with http:// or https://."),
            OriginError::HasPath => format!(
                "\"{raw}\" must be only the start of the address, without a path, such as https://mypc.example.ts.net."
            ),
            OriginError::Ipv6 => format!(
                "\"{raw}\": IPv6 addresses are not supported; use a host name or an IPv4 address."
            ),
            OriginError::Wildcard => {
                format!("\"{raw}\": wildcards are not supported; add each address.")
            }
            OriginError::BadHost | OriginError::BadPort => {
                format!("\"{raw}\" is not a valid address.")
            }
        }
    }
}

impl ProxyOrigin {
    /// Reads `<scheme>://<host>[:<port>]` (one trailing `/` allowed). The scheme is `http` or
    /// `https`, any case; the host a host name or an IPv4 address, a trailing `.` dropped; the
    /// port 1-65535, the scheme's default when left out. When several things are wrong, the
    /// first in the order of `OriginError`'s variants is reported.
    pub fn parse(raw: &str) -> Result<ProxyOrigin, OriginError> {
        let (scheme, rest) = raw.split_once("://").ok_or(OriginError::NoScheme)?;
        let scheme = match scheme.to_ascii_lowercase().as_str() {
            "http" => Scheme::Http,
            "https" => Scheme::Https,
            _ => return Err(OriginError::BadScheme),
        };
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        if rest.contains(['/', '?', '#']) {
            return Err(OriginError::HasPath);
        }
        if rest.starts_with('[') {
            return Err(OriginError::Ipv6);
        }
        if rest.contains('*') {
            return Err(OriginError::Wildcard);
        }
        let (host, port) = match rest.rsplit_once(':') {
            Some((host, port)) => {
                let port = Some(port)
                    .filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
                    .and_then(|p| p.parse::<u16>().ok())
                    .filter(|&p| p != 0)
                    .ok_or(OriginError::BadPort)?;
                (host, port)
            }
            None => (rest, scheme.default_port()),
        };
        let host = host.to_ascii_lowercase();
        let host = host.strip_suffix('.').unwrap_or(&host);
        let valid = !host.is_empty()
            && host.len() <= 253
            && host
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
            && host.split('.').all(|label| (1..=63).contains(&label.len()));
        if !valid {
            return Err(OriginError::BadHost);
        }
        Ok(ProxyOrigin {
            scheme,
            host: host.to_string(),
            port,
        })
    }

    pub fn scheme(&self) -> Scheme {
        self.scheme
    }

    /// In lower case, without a trailing `.`.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Always filled in, also when it is the scheme's default.
    pub fn port(&self) -> u16 {
        self.port
    }
}

/// The normal form: `https://mypc.example.ts.net`, `http://192.168.1.103:8080`; the scheme's
/// default port is left out.
impl fmt::Display for ProxyOrigin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}://{}", self.scheme.name(), self.host)?;
        if self.port != self.scheme.default_port() {
            write!(f, ":{}", self.port)?;
        }
        Ok(())
    }
}

/// A setting. Its name (`name`) is what the command line uses; its key in config.json is `json_key`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Autostart,
    Port,
    UpdateCheck,
    ProxyOrigins,
}

impl Key {
    /// Every key, by name.
    pub const ALL: [Key; 4] = [
        Key::Autostart,
        Key::Port,
        Key::UpdateCheck,
        Key::ProxyOrigins,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Key::Autostart => "autostart",
            Key::Port => "port",
            Key::UpdateCheck => "update-check",
            Key::ProxyOrigins => "proxy-origins",
        }
    }

    /// The key in config.json.
    pub fn json_key(self) -> &'static str {
        match self {
            Key::Autostart => "autostart",
            Key::Port => "port",
            Key::UpdateCheck => "updateCheck",
            Key::ProxyOrigins => "proxyOrigins",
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
    if let Some(v) = map.get(Key::ProxyOrigins.json_key()) {
        let not_a_list =
            || ConfigError::Invalid("\"proxyOrigins\" must be a list of addresses".into());
        let raws = v
            .as_array()
            .ok_or_else(not_a_list)?
            .iter()
            .map(|item| item.as_str().ok_or_else(not_a_list))
            .collect::<Result<Vec<_>, _>>()?;
        config.proxy_origins = raws
            .into_iter()
            .map(|raw| {
                ProxyOrigin::parse(raw).map_err(|e| {
                    ConfigError::Invalid(format!("\"proxyOrigins\": {}", e.message(raw)))
                })
            })
            .collect::<Result<_, _>>()?;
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
        Key::ProxyOrigins => Value::Array(
            config
                .proxy_origins
                .iter()
                .map(|o| Value::String(o.to_string()))
                .collect(),
        ),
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
