//! The sessions and what goes with them: the session list and its agents' CLIs ([`sessions`]),
//! the agents' quotas, their MCP endpoint (`/mcp`), the pictures they show and are sent, their
//! prompts, and signing in to their accounts.

pub mod agent_mcp;
pub mod attachments;
mod errors;
mod hooks;
mod launch_plugins;
pub mod pictures;
pub mod prompts;
pub mod quotas;
pub mod sessions;
pub mod sessions_api;
pub mod sign_ins;
mod state;
#[cfg(test)]
mod store;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

use std::sync::Arc;

use axum::Router;
use axum::routing::post;
use hub_agent_base::{AgentEnv, Kinds};
use hub_base::store::Migration;
use hub_base::tool::AgentTool;
use hub_files::FilesState;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::watch;

use sessions::Notice;

pub use hooks::Hooks;
pub use launch_plugins::LaunchPlugins;
pub use state::SessionsState;

/// See `migrations/README.md`.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        number: 3,
        sql: include_str!("../migrations/0003_sessions.sql"),
    },
    Migration {
        number: 4,
        sql: include_str!("../migrations/0004_session_resumes.sql"),
    },
    Migration {
        number: 6,
        sql: include_str!("../migrations/0006_session_marks.sql"),
    },
    Migration {
        number: 8,
        sql: include_str!("../migrations/0008_drop_session_resumes.sql"),
    },
    Migration {
        number: 9,
        sql: include_str!("../migrations/0009_pictures.sql"),
    },
    Migration {
        number: 12,
        sql: include_str!("../migrations/0012_session_title_by_user.sql"),
    },
    Migration {
        number: 15,
        sql: include_str!("../migrations/0015_recent_folders.sql"),
    },
];

/// What this part needs of others.
pub struct Deps {
    pub kinds: Kinds,
    /// Where agents are looked at; `None` when the home folder is unknown.
    pub agent_env: Option<AgentEnv>,
    pub files: FilesState,
    /// The agents' tools of the other parts, listed after this part's own.
    pub tools: Vec<Arc<dyn AgentTool>>,
    /// How many browsers have an event socket open; the quotas are read while there is one.
    pub browsers: watch::Receiver<usize>,
    /// Where the notices of the sessions go; `None` gives none.
    pub notices: Option<UnboundedSender<Notice>>,
}

pub fn routes() -> Router<SessionsState> {
    Router::new()
        .route(agent_mcp::MCP_PATH, post(agent_mcp::handle))
        .merge(sessions_api::routes())
        .merge(quotas::api::routes())
        .merge(pictures::api::routes())
        .merge(attachments::api::routes())
        .merge(prompts::routes())
        .merge(sign_ins::api::routes())
}
