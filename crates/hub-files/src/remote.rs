use async_trait::async_trait;
use axum::http::HeaderMap;
use axum::response::Response;

use crate::view::PathStyle;

/// The files of the other machines, for previews. An `Err` and the answer of `get` go to the
/// browser as they are.
#[async_trait]
pub trait RemoteFiles: Send + Sync {
    /// How `machine` spells its paths; `Err` when it cannot be reached now.
    fn style_of(&self, machine: &str) -> Result<PathStyle, Response>;

    /// `GET /api/<rest>` of `machine`; `rest` holds the query, percent-encoded. Of the headers
    /// only `extra` goes out.
    async fn get(&self, machine: &str, rest: &str, extra: HeaderMap) -> Response;
}
