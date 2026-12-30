use std::collections::BTreeMap;
use std::path::PathBuf;

use async_trait::async_trait;

#[async_trait]
pub trait SessionPlaces: Send + Sync {
    async fn place_of(&self, id: &str) -> Result<(String, PathBuf), PlaceError>;

    fn switches_of(&self, id: &str) -> Option<BTreeMap<String, bool>>;
}

pub enum PlaceError {
    NotFound,
    Internal(String),
}
