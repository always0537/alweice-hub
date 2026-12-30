use async_trait::async_trait;
use axum::http::HeaderMap;
use axum::response::Response;

use crate::view::PathStyle;

#[async_trait]
pub trait RemoteFiles: Send + Sync {
    fn style_of(&self, machine: &str) -> Result<PathStyle, Response>;

    async fn get(&self, machine: &str, rest: &str, extra: HeaderMap) -> Response;
}
