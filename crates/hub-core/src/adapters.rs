//! What the parts of the core need of each other, handed to them as they are made.

use std::sync::Arc;

use async_trait::async_trait;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};

use crate::error::ApiError;
use crate::files::RemoteFiles;
use crate::files::view::PathStyle;
use crate::machines::forward::forward_get;
use crate::machines::{Machines, Route};

pub(crate) struct MachineFiles(pub Arc<Machines>);

#[async_trait]
impl RemoteFiles for MachineFiles {
    fn style_of(&self, machine: &str) -> Result<PathStyle, Response> {
        let id = machine.to_string();
        let Some(view) = self.0.get(&id) else {
            return Err(ApiError::machine_not_found().into_response());
        };
        match self.0.route(&id) {
            Route::Up { .. } => Ok(PathStyle::of_os(&view.os)),
            Route::Offline => Err(ApiError::machine_offline().into_response()),
            Route::Incompatible => Err(ApiError::machine_incompatible().into_response()),
        }
    }

    async fn get(&self, machine: &str, rest: &str, extra: HeaderMap) -> Response {
        forward_get(&self.0, &machine.to_string(), rest, extra).await
    }
}
