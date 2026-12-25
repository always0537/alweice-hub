//! What a marketplace offers: `.claude-plugin/marketplace.json` in the root of its repository.

use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::Path;

use serde::Serialize;
use serde_json::{Map, Value, json};

use super::address;
use super::folder::{Folder, is_name, relative};
use crate::auth::sha256_hex;
use crate::files::manage::{Os, names};

const FILE: &str = ".claude-plugin/marketplace.json";

/// The fields that say what a plugin holds. They count in a marketplace entry as they do in the
/// plugin's own `plugin.json`.
const COMPONENTS: [&str; 14] = [
    "skills",
    "mcpServers",
    "commands",
    "agents",
    "hooks",
    "lspServers",
    "outputStyles",
    "themes",
    "monitors",
    "workflows",
    "channels",
    "userConfig",
    "dependencies",
    "experimental",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Marketplace {
    pub name: String,
    /// In the order they are written.
    pub plugins: Vec<Entry>,
}

/// One plugin a marketplace offers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    /// Safe as a folder's name, unless `source` is [`Source::Unsupported`].
    pub name: String,
    pub description: Option<String>,
    pub version: Option<String>,
    pub source: Source,
    /// The entry's own `skills`, `mcpServers`, `hooks` and so on, as they are written.
    pub overrides: Map<String, Value>,
}

impl Entry {
    /// Another one whenever anything in the entry is.
    pub(super) fn id(&self) -> String {
        sha256_hex(&json!(self).to_string())
    }
}

/// Where a plugin's files are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Source {
    /// In the marketplace's repository: `/` between parts, empty for its root. It may not exist.
    Path(String),
    Git {
        url: String,
        /// The plugin's folder in that repository; `None` for its root.
        path: Option<String>,
        rev: Option<Rev>,
    },
    /// Nothing the Hub can or may download.
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Rev {
    /// A branch or a tag.
    Ref(String),
    /// A whole commit id, in lower case.
    Sha(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarketError {
    /// The repository has no `marketplace.json`.
    Missing,
    /// It has one that cannot be read, and why.
    Invalid(String),
}

/// Reads the marketplace whose repository is at `root`. An entry that makes no sense does not
/// stop the others: it is [`Source::Unsupported`], or left out when it has no name.
pub fn read_marketplace(root: &Path) -> Result<Marketplace, MarketError> {
    let invalid = |why: &str| MarketError::Invalid(why.to_string());
    let folder = Folder::open(root).map_err(|e| match e.kind() {
        ErrorKind::NotFound => MarketError::Missing,
        _ => MarketError::Invalid(e.to_string()),
    })?;
    let text = folder
        .text(FILE)
        .map_err(MarketError::Invalid)?
        .ok_or(MarketError::Missing)?;
    let json: Value = serde_json::from_str(&text)
        .map_err(|e| MarketError::Invalid(format!("{FILE} is not valid JSON: {e}")))?;
    let name = json["name"]
        .as_str()
        .ok_or_else(|| invalid("the marketplace has no name"))?;
    if !is_name(name) {
        return Err(invalid("the marketplace's name is not allowed"));
    }
    let entries = json["plugins"]
        .as_array()
        .ok_or_else(|| invalid("the marketplace has no list of plugins"))?;

    let plugin_root = json["metadata"]["pluginRoot"].as_str();
    let mut seen = HashSet::new();
    let plugins = entries
        .iter()
        .filter_map(|entry| read_entry(entry, plugin_root))
        .filter(|entry| seen.insert(entry.name.to_lowercase()))
        .collect();
    Ok(Marketplace {
        name: name.to_string(),
        plugins,
    })
}

fn read_entry(json: &Value, plugin_root: Option<&str>) -> Option<Entry> {
    let name = json["name"].as_str()?;
    let source = if is_name(name) {
        read_source(&json["source"], plugin_root).unwrap_or(Source::Unsupported)
    } else {
        Source::Unsupported
    };
    let overrides = COMPONENTS
        .iter()
        .filter_map(|key| Some((key.to_string(), json.get(key)?.clone())))
        .collect();
    Some(Entry {
        name: name.to_string(),
        description: text_field(json, "description"),
        version: text_field(json, "version"),
        source,
        overrides,
    })
}

/// The text at `key`; `None` when it is blank or no text.
pub(super) fn text_field(json: &Value, key: &str) -> Option<String> {
    let text = json[key].as_str()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// `None` for a source that is not supported.
fn read_source(source: &Value, plugin_root: Option<&str>) -> Option<Source> {
    if let Some(raw) = source.as_str() {
        return read_path(raw, plugin_root).map(Source::Path);
    }
    let (url, path) = match source["source"].as_str()? {
        "github" => (address::on_github(source["repo"].as_str()?).ok()?.url, None),
        "url" => (address::parse(source["url"].as_str()?).ok()?.url, None),
        "git-subdir" => {
            let path = relative(source["path"].as_str()?)?;
            let url = address::parse(source["url"].as_str()?).ok()?.url;
            (url, Some(path).filter(|path| !path.is_empty()))
        }
        _ => return None,
    };
    let rev = read_rev(&source["ref"], &source["sha"])?;
    Some(Source::Git { url, path, rev })
}

fn read_path(raw: &str, plugin_root: Option<&str>) -> Option<String> {
    if raw == "." || raw.starts_with("./") {
        return relative(raw);
    }
    // One name alone; `check` refuses a `/`.
    names::check(Os::Windows, raw).ok()?;
    let root = relative(plugin_root?)?;
    relative(&format!("./{root}/{raw}"))
}

/// The outer `None` is a revision git must not be given.
fn read_rev(name: &Value, sha: &Value) -> Option<Option<Rev>> {
    let name = match name {
        Value::Null => None,
        name => Some(name.as_str().filter(|name| is_ref(name))?),
    };
    let sha = match sha {
        Value::Null => None,
        sha => Some(sha.as_str().filter(|sha| is_sha(sha))?),
    };
    Some(match (sha, name) {
        (Some(sha), _) => Some(Rev::Sha(sha.to_ascii_lowercase())),
        (None, Some(name)) => Some(Rev::Ref(name.to_string())),
        (None, None) => None,
    })
}

fn is_ref(name: &str) -> bool {
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '-');
    !name.is_empty() && !name.starts_with('-') && !name.contains("..") && name.chars().all(ok)
}

fn is_sha(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests;
