use std::collections::BTreeMap;
use std::path::PathBuf;

use async_trait::async_trait;

/// What the plugins ask of the sessions.
#[async_trait]
pub trait SessionPlaces: Send + Sync {
    /// The id of the agent of the session `id`, and the folder it works in.
    async fn place_of(&self, id: &str) -> Result<(String, PathBuf), PlaceError>;

    /// The project's plugins the running session `id` was started with; `None` when it does not
    /// run (or starts).
    fn switches_of(&self, id: &str) -> Option<BTreeMap<String, bool>>;
}

pub enum PlaceError {
    /// There is no such session.
    NotFound,
    /// For the log.
    Internal(String),
}
