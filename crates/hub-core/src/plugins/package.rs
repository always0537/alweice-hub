//! The store: the Hub's own marketplace, which every agent installs from (ADR-53-1). A plugin is
//! packed again for it, so that every agent gets the same content and none of them reads a
//! manifest made for that agent alone.
//!
//! What is installed is what has a marker file in the store; the index the agents read follows
//! from that.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};

use hub_agent::plugins::{MARKER_FILE, Marker};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::folder::{Folder, is_name, same_name};
use super::inspect::{self, Found, MANIFEST, MCP_FILE, SKILL_FILE, SkillDir};
use super::market::{Entry, text_field};
use super::service::{NotSwapped, move_folder, swap};
use crate::files::manage::place::{
    EntryKind, PlaceError, children, place_no_replace, walk_no_follow,
};
use crate::files::transfer::target::hex;
use crate::files::trash::remove_item;
use crate::ids::new_hex_id;

const PLUGINS: &str = "plugins";
const INDEX: &str = ".claude-plugin/marketplace.json";
pub(super) const TMP: &str = ".tmp-";
/// Before the plugin's name: the folder of the one that is being replaced.
const OLD: &str = ".old-";

/// What is left out of the plugin's own folder: git's files, and what tells an agent how to load
/// the plugin, which is written again.
const LEFT_OUT: [&str; 11] = [
    ".git",
    ".claude-plugin",
    ".codex-plugin",
    ".antigravity-plugin",
    ".gemini-plugin",
    "plugin.json",
    MCP_FILE,
    "mcp.json",
    "mcp_config.json",
    "hooks.json",
    MARKER_FILE,
];

struct Limits {
    /// Files, and links followed: a link to a folder above it never ends otherwise.
    files: usize,
    bytes: u64,
}

const LIMITS: Limits = Limits {
    files: 5_000,
    bytes: 200 * 1024 * 1024,
};

/// A plugin in the store.
#[derive(Debug, Clone, PartialEq)]
pub struct Installed {
    pub marker: Marker,
    /// `None` when the plugin has none of its own.
    pub version: Option<String>,
    pub description: Option<String>,
    pub skills: usize,
    /// Each MCP server's settings by its name.
    pub mcp: BTreeMap<String, Value>,
    pub claude_only_text: bool,
}

/// Packs the plugin `entry` in `dir`, where [`inspect::inspect`] found `found`, into
/// `store/plugins/<name>`, with `origin` as its marker but for the [`content_id`], which is added
/// here, and puts it in the index. An error says why it was not; nothing of the plugin is in the
/// store then.
pub fn package(
    dir: &Path,
    entry: &Entry,
    found: &Found,
    store: &Path,
    market_name: &str,
    origin: &Marker,
) -> Result<(), String> {
    package_within(dir, entry, found, store, market_name, origin, &LIMITS)
}

fn package_within(
    dir: &Path,
    entry: &Entry,
    found: &Found,
    store: &Path,
    market_name: &str,
    origin: &Marker,
    limits: &Limits,
) -> Result<(), String> {
    let name = &entry.name;
    let ready = Ready::new(dir, entry, name, found, limits)?;
    let plugins = store.join(PLUGINS);
    fs::create_dir_all(&plugins).map_err(|e| format!("cannot make the store: {e}"))?;
    for there in folders_named(store, name)? {
        if Marker::read(&there).is_some() {
            return Err(format!("{name} is already installed"));
        }
        remove_item(&there).map_err(|e| format!("cannot remove what was left of {name}: {e}"))?;
    }

    let tmp = ready.write(store, name, origin)?;
    let to = plugins.join(name);
    place_no_replace(&tmp.0, &to).map_err(|e| match e {
        PlaceError::Exists => format!("{name} is already installed"),
        PlaceError::Io(e) => format!("cannot put {name} in the store: {e}"),
    })?;
    rebuild_index(store, market_name).inspect_err(|_| {
        let _ = fs::remove_file(to.join(MARKER_FILE));
        let _ = remove_item(&to);
    })
}

/// Why [`replace`] changed nothing.
#[derive(Debug, PartialEq)]
pub enum NotReplaced {
    /// A program has files of the installed one open.
    InUse,
    Failed(String),
}

impl From<String> for NotReplaced {
    fn from(why: String) -> NotReplaced {
        NotReplaced::Failed(why)
    }
}

/// [`package`] for a plugin that is installed: puts what is in `dir` in its place. `origin` has
/// the name it is installed under, which `entry` may have in another case. After an error the
/// installed one is whole.
pub fn replace(
    dir: &Path,
    entry: &Entry,
    found: &Found,
    store: &Path,
    market_name: &str,
    origin: &Marker,
) -> Result<(), NotReplaced> {
    replace_with(dir, entry, found, store, market_name, origin, &move_folder)
}

fn replace_with(
    dir: &Path,
    entry: &Entry,
    found: &Found,
    store: &Path,
    market_name: &str,
    origin: &Marker,
    move_to: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> Result<(), NotReplaced> {
    let name = &origin.plugin;
    let ready = Ready::new(dir, entry, name, found, &LIMITS)?;
    let current = folder(store, name);
    if Marker::read(&current).is_none() {
        return Err(format!("{name} is not installed").into());
    }
    // An earlier one that could not be deleted.
    remove_old(store, name, move_to)?;
    let tmp = ready.write(store, name, origin)?;
    let old = store.join(format!("{OLD}{name}"));
    let index = || rebuild_index(store, market_name);
    swap(&tmp.0, &current, &old, move_to, index).map_err(|e| match e {
        NotSwapped::Old(e) if is_in_use(&e) => NotReplaced::InUse,
        NotSwapped::Old(e) => format!("cannot move the old {name} away: {e}").into(),
        NotSwapped::New(e) => format!("cannot put {name} in the store: {e}").into(),
        NotSwapped::Keep(why) => why.into(),
    })?;
    // Left for later when it cannot be.
    let _ = remove_old(store, name, move_to);
    Ok(())
}

/// Whether a folder could not be moved because a program has a file in it open. Windows says
/// that no access is allowed then.
fn is_in_use(e: &io::Error) -> bool {
    hub_platform::is_file_in_use(e)
        || (e.kind() == ErrorKind::PermissionDenied
            && hub_platform::host_os() == hub_platform::HostOs::Windows)
}

/// Deletes what [`replace`] left of the plugin `name`. It gets another name first, under which
/// [`put_right`] does not put it back; an error says that it could not.
fn remove_old(
    store: &Path,
    name: &str,
    move_to: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> Result<(), String> {
    for (old, of) in old_ones(store) {
        if same_name(&of, name) {
            let gone = Tmp::new(store);
            move_to(&old, &gone.0).map_err(|e| format!("cannot remove an old {name}: {e}"))?;
        }
    }
    Ok(())
}

/// The folders [`replace`] left in the store, each with the plugin's name.
fn old_ones(store: &Path) -> Vec<(PathBuf, String)> {
    let names = children(store).unwrap_or_default().into_iter();
    let old = names.filter_map(|name| {
        let of = name.to_str()?.strip_prefix(OLD)?.to_string();
        Some((store.join(name), of))
    });
    old.collect()
}

/// Ends what a Hub that stopped while it replaced a plugin left: the old one is put back when
/// there is no new one, and deleted when there is. Call it before [`sweep`].
pub fn put_right(store: &Path) {
    for (old, name) in old_ones(store) {
        match folders_named(store, &name) {
            Ok(there) if there.is_empty() => {
                let _ = move_folder(&old, &folder(store, &name));
            }
            Ok(_) => {
                let _ = remove_old(store, &name, &move_folder);
            }
            Err(_) => {}
        }
    }
}

/// A plugin that can be packed.
struct Ready {
    contents: Contents,
    /// Their [`content_id`].
    id: String,
}

impl Ready {
    /// The plugin `entry` in `dir`, to be packed as `name`.
    fn new(
        dir: &Path,
        entry: &Entry,
        name: &str,
        found: &Found,
        limits: &Limits,
    ) -> Result<Ready, String> {
        if !is_name(name) {
            return Err(format!("{name} cannot be a plugin's name"));
        }
        if !found.can_install() {
            return Err(format!("{name} cannot be installed"));
        }
        let contents = Contents::of(dir, entry, name, found, limits)?;
        let id = contents.id()?;
        Ok(Ready { contents, id })
    }

    /// Writes it to a new folder in the store, with its marker.
    fn write(self, store: &Path, name: &str, origin: &Marker) -> Result<Tmp, String> {
        let tmp = Tmp::new(store);
        let failed = |rel: &str, e: io::Error| format!("cannot write {rel}: {e}");
        for (rel, from) in &self.contents.files {
            copy(from, &tmp.0.join(rel)).map_err(|e| failed(rel, e))?;
        }
        let mut manifest = self.contents.manifest;
        if manifest.get("version").is_none() {
            manifest["version"] = json!(no_version(&origin.commit));
        }
        let marker = Marker {
            plugin: name.to_string(),
            content: Some(self.id),
            ..origin.clone()
        };
        let mut made = vec![(MANIFEST, manifest), (MARKER_FILE, json!(marker))];
        made.extend(self.contents.mcp.map(|mcp| (MCP_FILE, mcp)));
        for (rel, json) in made {
            write_json(&tmp.0.join(rel), &json).map_err(|e| failed(rel, e))?;
        }
        Ok(tmp)
    }
}

/// What a plugin is packed as, but for its marker file.
struct Contents {
    /// Each file's place in the packed plugin, and where it is now.
    files: BTreeMap<String, PathBuf>,
    /// The new `plugin.json`, without a version when the plugin has none.
    manifest: Value,
    /// The new `.mcp.json`; `None` without MCP servers.
    mcp: Option<Value>,
}

impl Contents {
    fn of(
        dir: &Path,
        entry: &Entry,
        name: &str,
        found: &Found,
        limits: &Limits,
    ) -> Result<Contents, String> {
        let folder = inspect::open(dir, entry)?;
        let files = plan(&folder, found, name, limits)?;
        let mut manifest = json!({"name": name});
        if let Some(version) = &found.version {
            manifest["version"] = json!(version);
        }
        if let Some(description) = &found.description {
            manifest["description"] = json!(description);
        }
        Ok(Contents {
            files,
            manifest,
            mcp: (!found.mcp.is_empty()).then(|| json!({"mcpServers": found.mcp})),
        })
    }

    fn id(&self) -> Result<String, String> {
        let mut parts: BTreeMap<&str, Part> = BTreeMap::new();
        for (rel, from) in &self.files {
            parts.insert(rel, Part::File(from));
        }
        parts.insert(MANIFEST, Part::Made(json_text(&self.manifest)));
        if let Some(mcp) = &self.mcp {
            parts.insert(MCP_FILE, Part::Made(json_text(mcp)));
        }
        id_of(&parts)
    }
}

/// The id of what [`package`] would pack as the plugin `name`: the same for the same content,
/// whatever commit it is at. An error says why it cannot be packed.
pub(super) fn content_id(
    dir: &Path,
    entry: &Entry,
    name: &str,
    found: &Found,
) -> Result<String, String> {
    Contents::of(dir, entry, name, found, &LIMITS)?.id()
}

/// The [`content_id`] of a plugin in the store, from its files as they are now. Only for one
/// whose marker has none: agents run plugins where they are, and a script can leave files there.
pub(super) fn packed_id(store: &Path, marker: &Marker) -> Result<String, String> {
    let dir = folder(store, &marker.plugin);
    let mut files = BTreeMap::new();
    for item in walk_no_follow(&dir) {
        let item = item.map_err(|e| format!("cannot read the plugin's files: {e}"))?;
        // Packing makes no links.
        if item.kind == EntryKind::File && item.rel != MARKER_FILE {
            files.insert(item.rel, item.path);
        }
    }
    let mut parts: BTreeMap<&str, Part> = files
        .iter()
        .map(|(rel, path)| (rel.as_str(), Part::File(path)))
        .collect();
    if let Some(path) = files.get(MANIFEST) {
        let manifest = fs::read(path).map_err(|e| format!("cannot read {MANIFEST}: {e}"))?;
        // One that is damaged counts as it is.
        if let Ok(Value::Object(mut manifest)) = serde_json::from_slice(&manifest) {
            if manifest.get("version") == Some(&json!(no_version(&marker.commit))) {
                manifest.remove("version");
            }
            let text = json_text(&Value::Object(manifest));
            parts.insert(MANIFEST, Part::Made(text));
        }
    }
    id_of(&parts)
}

/// The content of a packed file.
enum Part<'a> {
    File(&'a Path),
    Made(String),
}

/// The SHA-256 over each file's place, whether it can be run, and its content, by place. The
/// length goes before each, so that no two ways to cut the same bytes give one id.
fn id_of(parts: &BTreeMap<&str, Part>) -> Result<String, String> {
    fn add(hash: &mut Sha256, bytes: &[u8]) {
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    }
    let mut hash = Sha256::new();
    for (rel, part) in parts {
        add(&mut hash, rel.as_bytes());
        match part {
            Part::Made(text) => {
                add(&mut hash, &[0]);
                add(&mut hash, text.as_bytes());
            }
            Part::File(path) => {
                add_file(&mut hash, path).map_err(|e| format!("cannot read {rel}: {e}"))?;
            }
        }
    }
    Ok(hex(&hash.finalize()))
}

fn add_file(hash: &mut Sha256, path: &Path) -> io::Result<()> {
    let mut file = fs::File::open(path)?;
    let meta = file.metadata()?;
    let can_run = hub_platform::unix_mode(&meta).is_some_and(|mode| mode & 0o111 != 0);
    hash.update(1_u64.to_le_bytes());
    hash.update([u8::from(can_run)]);
    hash.update(meta.len().to_le_bytes());
    let mut buffer = vec![0; 64 * 1024];
    let mut left = meta.len();
    loop {
        let read = match file.read(&mut buffer) {
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            read => read?,
        };
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
        left = left
            .checked_sub(read as u64)
            .ok_or_else(|| io::Error::other("it changed while it was read"))?;
    }
    match left {
        0 => Ok(()),
        _ => Err(io::Error::other("it changed while it was read")),
    }
}

/// The version a plugin without one is packed with: agents want one, and a new commit has to
/// look like a new version. The `g` is for a commit like `0123456`: a number that starts with 0 is
/// not allowed there.
fn no_version(commit: &str) -> String {
    format!("0.0.0-g{}", commit.chars().take(7).collect::<String>())
}

/// Whether `version` is a [`no_version`] one.
pub(super) fn is_no_version(version: &str) -> bool {
    version.starts_with("0.0.0-g")
}

/// The files to pack: each one's place in the packed plugin and where it is now.
fn plan(
    folder: &Folder,
    found: &Found,
    plugin: &str,
    limits: &Limits,
) -> Result<BTreeMap<String, PathBuf>, String> {
    let mut names: Vec<&str> = Vec::new();
    for skill in &found.skills {
        if names.iter().any(|name| same_name(name, &skill.name)) {
            return Err(format!("two skills are called {}", skill.name));
        }
        names.push(&skill.name);
    }

    let layout = Layout {
        skills: &found.skills,
        plugin,
    };
    let mut files = BTreeMap::new();
    let (mut count, mut bytes) = (0, 0);
    let mut pending = vec![(folder.real().to_path_buf(), String::new())];
    while let Some((root, under)) = pending.pop() {
        for item in walk_no_follow(&root) {
            let item = item.map_err(|e| format!("cannot read the plugin's files: {e}"))?;
            let rel = match (under.as_str(), item.rel.as_str()) {
                ("", rel) => rel.to_string(),
                (under, "") => under.to_string(),
                (under, rel) => format!("{under}/{rel}"),
            };
            if item.kind == EntryKind::Dir || !layout.wants(&rel) {
                continue;
            }
            let below = item.path.strip_prefix(&root).unwrap_or(&item.path);
            if below.to_str().is_none() {
                return Err(format!("the name of {rel} is not UTF-8"));
            }
            count += 1;
            if count > limits.files {
                return Err(format!("more than {} files", limits.files));
            }
            match item.kind {
                EntryKind::Link => {
                    let real = fs::canonicalize(&item.path)
                        .map_err(|e| format!("cannot follow the link {rel}: {e}"))?;
                    if !real.starts_with(folder.real()) {
                        return Err(format!("{rel} is a link to outside the plugin's folder"));
                    }
                    pending.push((real, rel));
                }
                EntryKind::File => {
                    bytes += item.len;
                    if bytes > limits.bytes {
                        return Err(format!("more than {} MB", limits.bytes / 1024 / 1024));
                    }
                    if let Some(to) = layout.place(&rel)
                        && files.insert(to.clone(), item.path).is_some()
                    {
                        return Err(format!("two files would be packed as {to}"));
                    }
                }
                EntryKind::Dir | EntryKind::Other => {
                    return Err(format!("{rel} is not a file"));
                }
            }
        }
    }
    for name in names {
        let text = format!("skills/{name}/{SKILL_FILE}");
        if !files.keys().any(|to| same_name(to, &text)) {
            return Err(format!("the skill {name} cannot be packed"));
        }
    }
    Ok(files)
}

/// Where each file of a plugin goes. Agents look for skills one level under `skills/` only.
struct Layout<'a> {
    skills: &'a [SkillDir],
    plugin: &'a str,
}

impl Layout<'_> {
    /// Whether the file `rel` is packed or, for a link, something in it could be.
    fn wants(&self, rel: &str) -> bool {
        self.place(rel).is_some()
            || (!in_git(rel) && self.skills.iter().any(|skill| is_under(&skill.path, rel)))
    }

    /// The place of the file `rel` in the packed plugin; `None` when it is left out.
    fn place(&self, rel: &str) -> Option<String> {
        if in_git(rel) {
            return None;
        }
        let skill = self
            .skills
            .iter()
            .filter(|skill| !skill.path.is_empty() && is_under(rel, &skill.path))
            .max_by_key(|skill| skill.path.len());
        if let Some(skill) = skill {
            return Some(format!("skills/{}{}", skill.name, &rel[skill.path.len()..]));
        }
        let top = rel.split('/').next().unwrap_or(rel);
        if LEFT_OUT.iter().any(|name| same_name(name, top)) {
            return None;
        }
        // A skill the plugin does not list: without this file no agent loads it, and the listed
        // ones still find its other files.
        let file = rel.rsplit('/').next().unwrap_or(rel);
        if same_name(top, "skills") && same_name(file, SKILL_FILE) {
            return None;
        }
        if self.skills.iter().any(|skill| skill.path.is_empty()) {
            return Some(format!("skills/{}/{rel}", self.plugin));
        }
        Some(rel.to_string())
    }
}

/// Whether `rel` is `folder` or in it.
fn is_under(rel: &str, folder: &str) -> bool {
    rel.strip_prefix(folder)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// A repository in a repository has git's files too, or a `.git` file.
fn in_git(rel: &str) -> bool {
    rel.split('/').any(|part| same_name(part, ".git"))
}

/// Copies the content of a file and, on Linux, whether it can be run. Not `fs::copy`: it keeps
/// the read-only attribute git gives files on Windows, and those cannot be deleted.
pub(super) fn copy(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut from = fs::File::open(from)?;
    io::copy(&mut from, &mut fs::File::create_new(to)?)?;
    match hub_platform::unix_mode(&from.metadata()?) {
        Some(mode) => hub_platform::set_unix_mode(to, 0o644 | (mode & 0o111)),
        None => Ok(()),
    }
}

fn write_json(to: &Path, json: &Value) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(to, json_text(json))
}

fn json_text(json: &Value) -> String {
    format!("{json:#}\n")
}

/// A new name in a folder (the store) for something not finished; deleted when dropped, if it is
/// still there. [`sweep`] deletes what a stopped Hub leaves.
pub(super) struct Tmp(pub PathBuf);

impl Tmp {
    pub fn new(folder: &Path) -> Tmp {
        Tmp(folder.join(format!("{TMP}{}", new_hex_id())))
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = remove_item(&self.0);
    }
}

pub(super) fn folder(store: &Path, name: &str) -> PathBuf {
    store.join(PLUGINS).join(name)
}

/// The folders of the store's plugins; none when there is no store yet.
fn plugin_folders(store: &Path) -> io::Result<Vec<PathBuf>> {
    let plugins = store.join(PLUGINS);
    let mut names = match children(&plugins) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        names => names?,
    };
    names.sort();
    Ok(names.into_iter().map(|name| plugins.join(name)).collect())
}

/// Those that are the plugin `name`'s; on Linux there can be several, in different cases.
fn folders_named(store: &Path, name: &str) -> Result<Vec<PathBuf>, String> {
    let is_named = |path: &PathBuf| {
        path.file_name()
            .and_then(|there| there.to_str())
            .is_some_and(|there| same_name(there, name))
    };
    let folders = plugin_folders(store).map_err(|e| format!("cannot read the store: {e}"))?;
    Ok(folders.into_iter().filter(is_named).collect())
}

/// The plugins in the store, by name. This, not the database, says what is installed.
pub fn installed(store: &Path) -> Vec<Installed> {
    scan(store).unwrap_or_default()
}

fn scan(store: &Path) -> io::Result<Vec<Installed>> {
    Ok(plugin_folders(store)?
        .iter()
        .filter_map(|dir| read_installed(dir))
        .collect())
}

fn read_installed(dir: &Path) -> Option<Installed> {
    let marker = Marker::read(dir)
        .filter(|marker| is_name(&marker.plugin) && dir.ends_with(&marker.plugin))?;
    let json = |rel: &str| -> Value {
        fs::read(dir.join(rel))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    };
    let manifest = json(MANIFEST);
    let mcp = match json(MCP_FILE).get_mut("mcpServers").map(Value::take) {
        Some(Value::Object(servers)) => servers.into_iter().collect(),
        _ => BTreeMap::new(),
    };
    let texts: Vec<Vec<u8>> = children(&dir.join("skills"))
        .unwrap_or_default()
        .iter()
        .filter_map(|name| fs::read(dir.join("skills").join(name).join(SKILL_FILE)).ok())
        .collect();
    Some(Installed {
        version: text_field(&manifest, "version")
            .filter(|version| *version != no_version(&marker.commit)),
        description: text_field(&manifest, "description"),
        skills: texts.len(),
        mcp,
        claude_only_text: texts
            .iter()
            .any(|text| inspect::is_claude_only(&String::from_utf8_lossy(text))),
        marker,
    })
}

/// Writes the store's `marketplace.json` again from [`installed`]. Call it before an agent reads
/// the store: whatever stopped half way, the index is right again.
pub fn rebuild_index(store: &Path, market_name: &str) -> Result<(), String> {
    let failed = |e: io::Error| format!("cannot write the store's index: {e}");
    let plugins: Vec<Value> = scan(store)
        .map_err(failed)?
        .into_iter()
        .map(|plugin| {
            let name = &plugin.marker.plugin;
            let mut entry = Map::new();
            entry.insert("name".into(), json!(name));
            entry.insert("source".into(), json!(format!("./{PLUGINS}/{name}")));
            let version = plugin
                .version
                .unwrap_or_else(|| no_version(&plugin.marker.commit));
            entry.insert("version".into(), json!(version));
            if let Some(description) = plugin.description {
                entry.insert("description".into(), json!(description));
            }
            Value::Object(entry)
        })
        .collect();
    let index = json!({
        "name": market_name,
        "owner": {"name": "Alweice Hub"},
        "plugins": plugins,
    });
    let to = store.join(INDEX);
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(failed)?;
    }
    let tmp = Tmp::new(store);
    write_json(&tmp.0, &index).map_err(failed)?;
    fs::rename(&tmp.0, &to).map_err(failed)
}

/// Takes the plugin `name` out of the store. Without its marker file it is gone; files still in
/// use are left for [`sweep`].
pub fn unpackage(store: &Path, market_name: &str, name: &str) -> Result<(), String> {
    unpackage_with(store, market_name, name, &remove_item)
}

fn unpackage_with(
    store: &Path,
    market_name: &str,
    name: &str,
    remove: &dyn Fn(&Path) -> io::Result<()>,
) -> Result<(), String> {
    // First: with it, the plugin would be back after the next start.
    remove_old(store, name, &move_folder)?;
    let folders = folders_named(store, name)?;
    for dir in &folders {
        match fs::remove_file(dir.join(MARKER_FILE)) {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                return Err(format!("cannot remove {name}: {e}"));
            }
            _ => {}
        }
    }
    rebuild_index(store, market_name)?;
    for dir in &folders {
        let _ = remove(dir);
    }
    Ok(())
}

/// Whether nothing is left that makes `name` an installed plugin, now or once [`put_right`] has
/// worked. An error, and one that is there but cannot be read, is not a no.
pub fn is_gone(store: &Path, name: &str) -> Result<bool, String> {
    let is_missing = |dir: &PathBuf| {
        fs::symlink_metadata(dir.join(MARKER_FILE)).is_err_and(|e| e.kind() == ErrorKind::NotFound)
    };
    let is_old = old_ones(store).iter().any(|(_, of)| same_name(of, name));
    Ok(!is_old && folders_named(store, name)?.iter().all(is_missing))
}

/// Deletes what a Hub that stopped half way left in the store: unfinished files, and plugins
/// without a marker file. What cannot be deleted stays. Call it before anything else uses the
/// store.
pub fn sweep(store: &Path) {
    let unfinished = children(store)
        .unwrap_or_default()
        .into_iter()
        .filter(|name| name.to_string_lossy().starts_with(TMP))
        .map(|name| store.join(name));
    let is_missing = |marker: PathBuf| {
        fs::symlink_metadata(marker).is_err_and(|e| e.kind() == ErrorKind::NotFound)
    };
    let unmarked = plugin_folders(store)
        .unwrap_or_default()
        .into_iter()
        .filter(|dir| dir.is_dir() && is_missing(dir.join(MARKER_FILE)));
    for left in unfinished.chain(unmarked) {
        let _ = remove_item(&left);
    }
}

#[cfg(test)]
mod tests;
