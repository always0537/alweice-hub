//! The MCP endpoint the Hub gives the agents it starts: the one way in for every core ability an
//! agent may use (PRD-24 decision 25). The endpoint owns the protocol, the keys, the tool list
//! and the guide; each ability is an [`AgentTool`] (ADR-24-9).
//!
//! Every launch of an agent gets a key of its own (ADR-24-6): only its SHA-256 is kept, a new
//! launch of the same conversation replaces it, and it stops working as soon as the
//! [`LaunchTicket`] is dropped.

mod asking;
mod http;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::Duration;

pub use http::MCP_PATH;
pub(crate) use http::handle;
pub use hub_base::tool::{
    AgentTool, PROTOCOL_VERSIONS, ToolContext, ToolDef, ToolError, ToolOutcome, ToolPrep,
    ToolSource,
};

use hub_base::auth::{same_secret, sha256_hex};
use hub_base::log::Log;
use hub_base::tool::Asker;

use crate::sessions::Sessions;

/// The folder under the data folder that holds one guide per running launch. No agent can
/// write to it; the core empties it when it starts.
pub const GUIDES_DIR: &str = "agent-guides";

/// The start of every guide (I7); the part of each mounted tool that has one follows. Kept short
/// and stable: the guide stays with the conversation (ADR-24-2), the tools' descriptions do not.
pub const GUIDE_HEADER: &str = "# Alweice Hub

This session runs inside Alweice Hub, and the user often reads the conversation on a phone. The
alweice-hub MCP server gives you tools; how to use each one is in its description. When to use
them without being asked is below.";

/// The running launch of a conversation, as `/mcp` needs it.
#[derive(Clone)]
struct Launch {
    /// The SHA-256 of its key.
    hash: String,
    ctx: ToolContext,
    asker: Asker,
    /// The tools mounted for this launch, in the order of the tool list.
    tools: Vec<Arc<dyn AgentTool>>,
    /// The tools of the [`ToolSource`] it got, listed after those.
    given: Arc<Vec<ToolDef>>,
    /// How long its agent waits for a call; `None` for as long as it takes.
    tool_wait: Option<Duration>,
}

/// The running launch of each conversation, by session.
type Registry = Mutex<HashMap<String, Launch>>;

fn lock(registry: &Registry) -> MutexGuard<'_, HashMap<String, Launch>> {
    registry.lock().unwrap_or_else(|p| p.into_inner())
}

/// The agent MCP endpoint's state: the tools, and the key of each running launch.
pub struct AgentMcp {
    data_dir: PathBuf,
    mcp_url: String,
    /// The core's version, for `initialize`.
    version: String,
    log: Log,
    tools: Vec<Arc<dyn AgentTool>>,
    /// Set once at the start of the core: it is made after the sessions, as it asks them whose a
    /// session is. Until then there are no other tools.
    source: OnceLock<Arc<dyn ToolSource>>,
    /// Where the user is asked. Weak: the sessions hold this.
    sessions: OnceLock<Weak<Sessions>>,
    registry: Arc<Registry>,
}

/// What a launch of an agent gets: the key for `/mcp` and the guide. Dropping it ends the
/// launch: the key stops working and the guide file is deleted (unless a newer launch of the
/// same conversation replaced it already).
///
/// Its `Debug` is written by hand and shows the key as `<hidden>`: the key must never reach a
/// log.
pub struct LaunchTicket {
    /// The Bearer token for `/mcp`: 64 lowercase hexadecimal characters.
    pub key: String,
    /// `http://127.0.0.1:<port>/mcp`.
    pub mcp_url: String,
    /// The guide; `""` when no tool is mounted.
    pub guide_text: String,
    /// `<data>/agent-guides/<session>.md`; holds `guide_text` while the launch runs (no file when
    /// no tool is mounted).
    pub guide_file: PathBuf,
    /// The folders the mounted tools need.
    pub extra_dirs: Vec<PathBuf>,
    /// The mounted tools allowed without asking the user (names without any prefix).
    pub auto_allow: Vec<String>,
    /// The mounted tools, in the order of the tool list. Empty: mount no MCP server and add no
    /// guide or folder.
    pub tools: Vec<String>,
    registry: Weak<Registry>,
    hash: String,
    session: String,
}

impl AgentMcp {
    /// Deletes the guides a previous run left behind: no launch is running yet.
    pub fn new(
        data_dir: PathBuf,
        port: u16,
        version: String,
        log: Log,
        tools: Vec<Arc<dyn AgentTool>>,
    ) -> AgentMcp {
        match fs::remove_dir_all(data_dir.join(GUIDES_DIR)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                log.error(&format!("Could not delete the old agent guides: {e}"));
            }
            _ => {}
        }
        AgentMcp {
            data_dir,
            mcp_url: format!("http://127.0.0.1:{port}/mcp"),
            version,
            log,
            tools,
            source: OnceLock::new(),
            sessions: OnceLock::new(),
            registry: Arc::default(),
        }
    }

    pub(crate) fn set_source(&self, source: Arc<dyn ToolSource>) {
        let _ = self.source.set(source);
    }

    pub(crate) fn set_sessions(&self, sessions: &Arc<Sessions>) {
        let _ = self.sessions.set(Arc::downgrade(sessions));
    }

    /// A new key and guide for a launch of the agent `asker`. The previous key of that
    /// conversation stops working. A tool whose `prepare` fails is left out; when the
    /// guide cannot be written no tool is mounted. Either way the key works. `tool_wait` is as
    /// [`AgentKind::tool_wait`](hub_agent_base::AgentKind::tool_wait), `from` as of
    /// [`ToolSource::tools`].
    pub async fn prepare_launch(
        &self,
        asker: Asker,
        tool_wait: Option<Duration>,
        from: Option<&str>,
    ) -> LaunchTicket {
        let session = asker.session.as_str();
        let key = new_key();
        let hash = sha256_hex(&key);
        let ctx = ToolContext {
            session: session.to_string(),
            cwd: asker.cwd.clone(),
            data_dir: self.data_dir.clone(),
        };
        let mut mounted = Vec::new();
        let mut guide = String::from(GUIDE_HEADER);
        let mut extra_dirs = Vec::new();
        for tool in &self.tools {
            match tool.prepare(&ctx) {
                Ok(prep) => {
                    if let Some(part) = &prep.guide {
                        guide.push_str("\n\n");
                        guide.push_str(part);
                    }
                    extra_dirs.extend(prep.extra_dirs);
                    mounted.push(tool.clone());
                }
                Err(e) => self.log.error(&format!(
                    "The agent tool {} is left out of session {session}: {e}",
                    tool.name()
                )),
            }
        }
        guide.push('\n');
        let mut given = match self.source.get() {
            Some(source) => source.tools(&asker, from).await,
            None => Vec::new(),
        };
        let guide_file = self.guide_file(session);
        // Held while the guide is written: an older launch of this conversation that ends now
        // must not delete the new guide (see `LaunchTicket`'s `drop`).
        let mut keys = lock(&self.registry);
        if mounted.is_empty() && given.is_empty() {
            let _ = fs::remove_file(&guide_file);
        } else if let Err(e) = write_guide(&guide_file, &guide) {
            self.log.error(&format!(
                "The agent guide of session {session} could not be written, so no tool is \
                 mounted: {e}"
            ));
            let _ = fs::remove_file(&guide_file);
            mounted.clear();
            given.clear();
        }
        if mounted.is_empty() && given.is_empty() {
            guide.clear();
            extra_dirs.clear();
        }
        let own = mounted
            .iter()
            .map(|t| (t.name().to_string(), t.auto_allow()));
        // Whether the user is asked about one of the others is up to its source, for each call: an
        // agent that asked too would ask twice.
        let others = given.iter().map(|tool| (tool.name.clone(), true));
        let tools: Vec<(String, bool)> = own.chain(others).collect();
        let session = asker.session.clone();
        keys.insert(
            session.clone(),
            Launch {
                hash: hash.clone(),
                ctx,
                asker,
                tools: mounted,
                given: Arc::new(given),
                tool_wait,
            },
        );
        drop(keys);
        LaunchTicket {
            key,
            mcp_url: self.mcp_url.clone(),
            guide_text: guide,
            guide_file,
            extra_dirs,
            auto_allow: tools
                .iter()
                .filter(|(_, auto_allow)| *auto_allow)
                .map(|(name, _)| name.clone())
                .collect(),
            tools: tools.into_iter().map(|(name, _)| name).collect(),
            registry: Arc::downgrade(&self.registry),
            hash,
            session,
        }
    }

    /// The conversations whose launch holds a working key.
    pub fn active_sessions(&self) -> HashSet<String> {
        lock(&self.registry).keys().cloned().collect()
    }

    /// The running launch whose key is `key`. Compares
    /// with every key in constant time, without stopping at a match (ADR-24-6).
    fn launch_of(&self, key: &str) -> Option<Launch> {
        let hash = sha256_hex(key);
        let mut found = None;
        for launch in lock(&self.registry).values() {
            if same_secret(&launch.hash, &hash) {
                found = Some(launch.clone());
            }
        }
        found
    }

    fn guide_file(&self, session: &str) -> PathBuf {
        self.data_dir.join(GUIDES_DIR).join(format!("{session}.md"))
    }
}

impl Drop for LaunchTicket {
    fn drop(&mut self) {
        let Some(registry) = self.registry.upgrade() else {
            return;
        };
        let mut keys = lock(&registry);
        if keys
            .get(&self.session)
            .is_some_and(|launch| launch.hash == self.hash)
        {
            keys.remove(&self.session);
            // Under the lock: a new launch of this conversation writes its guide under it too,
            // so it cannot come between the check and the delete.
            let _ = fs::remove_file(&self.guide_file);
        }
    }
}

impl fmt::Debug for LaunchTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LaunchTicket")
            .field("key", &"<hidden>")
            .field("mcp_url", &self.mcp_url)
            .field("guide_file", &self.guide_file)
            .field("extra_dirs", &self.extra_dirs)
            .field("auto_allow", &self.auto_allow)
            .field("tools", &self.tools)
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

/// 32 random bytes as 64 lowercase hexadecimal characters.
pub(crate) fn new_key() -> String {
    rand::random::<[u8; 32]>()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn write_guide(file: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(file, text)
}

#[cfg(test)]
mod tests;
