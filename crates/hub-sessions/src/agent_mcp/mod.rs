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
use hub_base::caller::new_key;
use hub_base::log::Log;
use hub_base::tool::Asker;

use crate::sessions::Sessions;

pub const GUIDES_DIR: &str = "agent-guides";

/// The agents keep the guide with the conversation: a change here reaches only new ones. The
/// tools' descriptions are read again at every start.
pub const GUIDE_HEADER: &str = "# Alweice Hub

This session runs inside Alweice Hub, and the user often reads the conversation on a phone. The
alweice-hub MCP server gives you tools; how to use each one is in its description. When to use
them without being asked is below.";

#[derive(Clone)]
struct Launch {
    hash: String,
    ctx: ToolContext,
    asker: Asker,
    tools: Vec<Arc<dyn AgentTool>>,
    given: Arc<Vec<ToolDef>>,
    tool_wait: Option<Duration>,
}

type Registry = Mutex<HashMap<String, Launch>>;

fn lock(registry: &Registry) -> MutexGuard<'_, HashMap<String, Launch>> {
    registry.lock().unwrap_or_else(|p| p.into_inner())
}

pub struct AgentMcp {
    data_dir: PathBuf,
    mcp_url: String,
    version: String,
    log: Log,
    tools: Vec<Arc<dyn AgentTool>>,
    source: OnceLock<Arc<dyn ToolSource>>,
    sessions: OnceLock<Weak<Sessions>>,
    registry: Arc<Registry>,
}

/// Its `Debug` hides the key: the key must never reach a log.
pub struct LaunchTicket {
    pub key: String,
    pub mcp_url: String,
    pub guide_text: String,
    pub guide_file: PathBuf,
    pub extra_dirs: Vec<PathBuf>,
    pub auto_allow: Vec<String>,
    pub tools: Vec<String>,
    registry: Weak<Registry>,
    hash: String,
    session: String,
}

impl AgentMcp {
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

    pub fn active_sessions(&self) -> HashSet<String> {
        lock(&self.registry).keys().cloned().collect()
    }

    /// Every key is compared in constant time, without stopping at a match.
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

fn write_guide(file: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(file, text)
}

#[cfg(test)]
mod tests;
