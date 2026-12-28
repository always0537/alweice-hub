//! What the tests of this crate and of those that use it share.

use std::sync::Arc;

use async_trait::async_trait;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use hub_base::PartEnv;
use hub_base::error::ApiError;
use hub_base::store::Migration;

use crate::view::PathStyle;
use crate::{Deps, RemoteFiles};

/// The upgrades a database needs for this part.
pub fn migrations() -> Vec<Migration> {
    [hub_base::store::MIGRATIONS, crate::MIGRATIONS].concat()
}

impl Deps {
    /// With no other machine.
    pub fn for_test(_env: &PartEnv) -> Deps {
        Deps {
            remote: Arc::new(NoMachines),
        }
    }
}

struct NoMachines;

#[async_trait]
impl RemoteFiles for NoMachines {
    fn style_of(&self, _machine: &str) -> Result<PathStyle, Response> {
        Err(ApiError::machine_not_found().into_response())
    }

    async fn get(&self, _machine: &str, _rest: &str, _extra: HeaderMap) -> Response {
        ApiError::machine_not_found().into_response()
    }
}
