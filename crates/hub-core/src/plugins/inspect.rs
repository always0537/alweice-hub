//! What a plugin holds, and whether the Hub can install it: only skills and MCP servers work in
//! every agent, so a plugin with anything else is shown but not installed.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;

use serde_json::{Map, Value};

use super::folder::{Folder, relative};
use super::market::{Entry, Source, text_field};
use crate::files::manage::place::{EntryKind, walk_no_follow};

pub(super) const MANIFEST: &str = ".claude-plugin/plugin.json";
pub(super) const MCP_FILE: &str = ".mcp.json";
pub(super) const SKILL_FILE: &str = "SKILL.md";

/// Something the Hub cannot install in every agent, by the name it is shown with.
pub type Extra = &'static str;

const HOOKS: Extra = "hooks";
const LSP: Extra = "LSP servers";
const BUNDLES: Extra = "MCP bundles";
const SHARED: Extra = "shared files";
pub(super) const SETTINGS: Extra = "settings";
pub(super) const DEPENDENCIES: Extra = "dependencies";

/// Every extra in the order they are shown, with the folder and the field that mean it. The ones
/// with neither, and what else means the others, are in [`inspect`].
const EXTRAS: [(Extra, Option<&str>, Option<&str>); 14] = [
    ("agents", Some("agents"), Some("agents")),
    (HOOKS, Some("hooks"), Some("hooks")),
    ("commands", Some("commands"), Some("commands")),
    (LSP, None, Some("lspServers")),
    ("output styles", Some("output-styles"), Some("outputStyles")),
    ("themes", Some("themes"), Some("themes")),
    ("monitors", Some("monitors"), Some("monitors")),
    ("workflows", Some("workflows"), Some("workflows")),
    ("programs", Some("bin"), None),
    ("channels", None, Some("channels")),
    (BUNDLES, None, None),
    (SETTINGS, None, Some("userConfig")),
    (DEPENDENCIES, None, Some("dependencies")),
    (SHARED, None, None),
];

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub version: Option<String>,
    pub description: Option<String>,
    pub skills: Vec<SkillDir>,
    /// Each MCP server's settings by its name.
    pub mcp: BTreeMap<String, Value>,
    /// What stops the plugin from being installed.
    pub extras: Vec<Extra>,
    /// Whether a skill has text only Claude Code understands. It can be installed all the same.
    pub claude_only_text: bool,
}

impl Found {
    pub fn can_install(&self) -> bool {
        self.extras.is_empty() && !(self.skills.is_empty() && self.mcp.is_empty())
    }
}

/// A folder with a `SKILL.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillDir {
    /// The folder's name; the plugin's name when it is the plugin's own folder.
    pub name: String,
    /// The folder under the plugin's, `/` between parts; empty for the plugin's own.
    pub path: String,
}

impl SkillDir {
    /// Whether it is where every agent looks for skills.
    pub(super) fn in_place(&self) -> bool {
        self.path == format!("skills/{}", self.name)
    }
}

/// Looks at the plugin `entry` in `dir`: the folder its source names, in the repository it is
/// in. An error says which file cannot be read.
pub fn inspect(dir: &Path, entry: &Entry) -> Result<Found, String> {
    let folder = open(dir, entry)?;
    let manifest = match folder.text(MANIFEST)? {
        Some(text) => object(MANIFEST, &text)?,
        None => Map::new(),
    };
    let fields = Fields([
        (MANIFEST, &manifest),
        ("marketplace.json", &entry.overrides),
    ]);

    let skills = find_skills(&folder, entry, &fields)?;
    let mut texts = Vec::new();
    for skill in &skills {
        let text = folder.text(&join(&skill.path, SKILL_FILE))?;
        texts.push(text.unwrap_or_default());
    }
    let (mcp, has_bundles) = find_servers(&folder, &fields)?;

    let mut extras = Vec::new();
    for (extra, dir, field) in EXTRAS {
        let more = match extra {
            HOOKS => texts.iter().any(|text| front_matter(text, HOOKS).is_some()),
            LSP => folder.find(".lsp.json")?.is_some(),
            BUNDLES => has_bundles,
            SHARED => may_break_when_moved(&skills, &texts, &mcp),
            _ => false,
        };
        let in_dir = match dir {
            Some(dir) => has_file(&folder, dir)?,
            None => false,
        };
        if more || in_dir || field.is_some_and(|field| fields.has(field)) {
            extras.push(extra);
        }
    }

    let manifest = Value::Object(manifest);
    Ok(Found {
        version: text_field(&manifest, "version").or_else(|| entry.version.clone()),
        description: text_field(&manifest, "description").or_else(|| entry.description.clone()),
        skills,
        mcp,
        extras,
        claude_only_text: texts.iter().any(|text| is_claude_only(text)),
    })
}

/// Whether packing could move files away from where a skill or an MCP server looks for them. A
/// simple rule on purpose: it also refuses some plugins that would work, reads no paths and
/// looks at no other files, so that few plugins are installed and then broken.
fn may_break_when_moved(
    skills: &[SkillDir],
    texts: &[String],
    mcp: &BTreeMap<String, Value>,
) -> bool {
    let looks_up = |text: &str| text.contains("../") || text.contains("${CLAUDE_PLUGIN_ROOT}");
    skills.iter().any(|skill| !skill.in_place())
        && (texts.iter().any(|text| looks_up(text))
            || mcp.values().any(|server| looks_up(&server.to_string())))
}

/// The plugin's folder, once it is sure that no link on the way to it leads out of its
/// repository.
pub(super) fn open(dir: &Path, entry: &Entry) -> Result<Folder, String> {
    let failed = |e: std::io::Error| match e.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => {
            "the plugin's folder does not exist".to_string()
        }
        _ => format!("cannot read the plugin's folder: {e}"),
    };
    let folder = Folder::open(dir).map_err(failed)?;
    let path = match &entry.source {
        Source::Path(path)
        | Source::Git {
            path: Some(path), ..
        } if !path.is_empty() => path,
        _ => return Ok(folder),
    };
    if dir.ends_with(path)
        && let Some(root) = dir.ancestors().nth(path.split('/').count())
        && !folder
            .real()
            .starts_with(Folder::open(root).map_err(failed)?.real())
    {
        return Err("the plugin's folder is a link to outside its repository".to_string());
    }
    Ok(folder)
}

/// The fields of the plugin's own manifest, then those of its marketplace entry, each with the
/// file it is in.
struct Fields<'a>([(&'static str, &'a Map<String, Value>); 2]);

impl<'a> Fields<'a> {
    /// Every value of `key` that is not empty.
    fn get(&self, key: &str) -> impl Iterator<Item = (&'static str, &'a Value)> {
        self.0
            .iter()
            .filter_map(|(file, fields)| Some((*file, fields.get(key)?)))
            .filter(|(_, value)| is_set(value))
    }

    /// Whether `key` is there and not empty; themes and monitors can be in `experimental` too.
    fn has(&self, key: &str) -> bool {
        self.get(key).next().is_some()
            || (matches!(key, "themes" | "monitors")
                && self
                    .get("experimental")
                    .any(|(_, value)| value.get(key).is_some_and(is_set)))
    }
}

fn is_set(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
        _ => true,
    }
}

fn join(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_string()
    } else {
        format!("{path}/{name}")
    }
}

/// Whether `rel` is a folder with a file somewhere in it.
fn has_file(folder: &Folder, rel: &str) -> Result<bool, String> {
    let Some(real) = folder.find(rel)?.filter(|real| real.is_dir()) else {
        return Ok(false);
    };
    for item in walk_no_follow(&real) {
        let item = item.map_err(|e| format!("cannot read {rel}: {e}"))?;
        if item.kind != EntryKind::Dir {
            return Ok(true);
        }
    }
    Ok(false)
}

fn find_skills(folder: &Folder, entry: &Entry, fields: &Fields) -> Result<Vec<SkillDir>, String> {
    let has_skill = |path: &str| Ok::<_, String>(folder.text(&join(path, SKILL_FILE))?.is_some());
    let skills_under = |path: &str| {
        let mut found = Vec::new();
        for name in folder.folders_in(path)? {
            let path = join(path, &name);
            if has_skill(&path)? {
                found.push(path);
            }
        }
        Ok::<_, String>(found)
    };

    let mut paths = Vec::new();
    // Measured with Claude Code: an entry for the whole repository that lists its skills has
    // those alone, so that one repository can offer several plugins.
    let only_listed = entry.source == Source::Path(String::new())
        && entry.overrides.get("skills").is_some_and(is_set);
    if !only_listed {
        paths.extend(skills_under(&folder.on_disk("skills")?)?);
    }
    for (file, value) in fields.get("skills") {
        for raw in path_list(value).ok_or_else(|| format!("the skills in {file} are no paths"))? {
            let path = relative(raw)
                .ok_or_else(|| format!("{raw} in {file} is not in the plugin's folder"))?;
            let path = folder.on_disk(&path)?;
            if has_skill(&path)? {
                paths.push(path);
            } else {
                paths.extend(skills_under(&path)?);
            }
        }
    }
    if paths.is_empty() && !only_listed && has_skill("")? {
        paths.push(String::new());
    }

    let mut found: Vec<SkillDir> = Vec::new();
    for path in paths {
        if found.iter().any(|skill| skill.path == path) {
            continue;
        }
        let name = match path.rsplit('/').next() {
            None | Some("") => entry.name.clone(),
            Some(name) => name.to_string(),
        };
        found.push(SkillDir { name, path });
    }
    Ok(found)
}

fn path_list(value: &Value) -> Option<Vec<&str>> {
    match value {
        Value::Array(items) => items.iter().map(Value::as_str).collect(),
        value => Some(vec![value.as_str()?]),
    }
}

/// The MCP servers, and whether some are given in a way that cannot be packed (a bundle to
/// download, for one).
fn find_servers(
    folder: &Folder,
    fields: &Fields,
) -> Result<(BTreeMap<String, Value>, bool), String> {
    let mut found = BTreeMap::new();
    let mut has_bundles = false;
    if let Some(text) = folder.text(MCP_FILE)? {
        add_servers(&mut found, MCP_FILE, servers_in(MCP_FILE, &text)?)?;
    }
    for (file, value) in fields.get("mcpServers") {
        match value {
            Value::Object(servers) => add_servers(&mut found, file, servers.clone())?,
            Value::String(raw) if is_json_path(raw) => {
                let path = relative(raw)
                    .ok_or_else(|| format!("{raw} in {file} is not in the plugin's folder"))?;
                let text = folder
                    .text(&path)?
                    .ok_or_else(|| format!("{path} does not exist"))?;
                add_servers(&mut found, &path, servers_in(&path, &text)?)?;
            }
            _ => has_bundles = true,
        }
    }
    Ok((found, has_bundles))
}

fn is_json_path(raw: &str) -> bool {
    raw.to_ascii_lowercase().ends_with(".json") && !raw.contains("://")
}

/// The servers a file lists, in `mcpServers` or without it.
fn servers_in(file: &str, text: &str) -> Result<Map<String, Value>, String> {
    let mut json = object(file, text)?;
    match json.remove("mcpServers") {
        Some(Value::Object(servers)) => Ok(servers),
        Some(_) => Err(format!("mcpServers in {file} is not an object")),
        None => Ok(json),
    }
}

fn add_servers(
    found: &mut BTreeMap<String, Value>,
    file: &str,
    servers: Map<String, Value>,
) -> Result<(), String> {
    for (name, settings) in servers {
        if !settings.is_object() {
            return Err(format!("the MCP server {name} in {file} is not an object"));
        }
        found.insert(name, settings);
    }
    Ok(())
}

fn object(file: &str, text: &str) -> Result<Map<String, Value>, String> {
    match serde_json::from_str(text) {
        Ok(Value::Object(fields)) => Ok(fields),
        Ok(_) => Err(format!("{file} is not a JSON object")),
        Err(e) => Err(format!("{file} is not valid JSON: {e}")),
    }
}

/// Whether a `SKILL.md` has something only Claude Code fills in or runs.
pub(super) fn is_claude_only(text: &str) -> bool {
    ["$ARGUMENTS", "${CLAUDE_", "!`"]
        .iter()
        .any(|mark| text.contains(mark))
        || front_matter(text, "context") == Some("fork")
}

/// The value of the outermost `key` in the YAML at the start of a `SKILL.md`, on the key's own
/// line; empty when it goes on below.
fn front_matter<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let quotes = |c: char| matches!(c, '"' | '\'');
    let mut found = None;
    for line in lines {
        if line.trim_end() == "---" {
            return found;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.trim_end().trim_matches(quotes) == key
        {
            let value = value.split(" #").next().unwrap_or(value);
            found = Some(value.trim().trim_matches(quotes));
        }
    }
    None
}

#[cfg(test)]
mod tests;
