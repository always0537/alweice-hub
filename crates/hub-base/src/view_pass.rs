use std::sync::{Mutex, MutexGuard, PoisonError};

use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Extension, Json, Router};
use serde_json::json;

use crate::auth::{Auth, AuthState};
use crate::body::{object, string_field};
use crate::error::ApiError;
use crate::lock::browser_sign_in;
use crate::paths::PathRules;
use crate::short_lived::ShortLived;

#[cfg(test)]
mod tests;

pub const VIEW_PASS_PATH: &str = "/api/view-pass";

const LIFE_SECS: i64 = 120;
const MAX_PASSES: usize = 50;

struct Grant {
    id_hash: String,
    path: String,
}

pub struct ViewPasses(Mutex<ShortLived<Grant>>);

impl Default for ViewPasses {
    fn default() -> ViewPasses {
        ViewPasses(Mutex::new(ShortLived::new(LIFE_SECS, MAX_PASSES)))
    }
}

impl ViewPasses {
    fn table(&self) -> MutexGuard<'_, ShortLived<Grant>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn issue(&self, grant: Grant, now: i64) -> String {
        self.table().issue(grant, now)
    }

    pub fn sign_in_for(&self, pass: &str, path: &str, now: i64) -> Option<String> {
        self.table()
            .get(pass, now)
            .filter(|grant| grant.path == path)
            .map(|grant| grant.id_hash.clone())
    }
}

pub fn routes(auth: AuthState, rules: PathRules) -> Router {
    Router::new()
        .route(VIEW_PASS_PATH, post(issue))
        .with_state((auth, rules))
}

async fn issue(
    State((state, rules)): State<(AuthState, PathRules)>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let id_hash = match browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(refused) => return refused,
    };
    let path = match picked_path(&rules, body) {
        Ok(path) => path,
        Err(e) => return e.into_response(),
    };
    let now = state.config.clock.now();
    let pass = state.view_passes.issue(Grant { id_hash, path }, now);
    Json(json!({ "pass": pass, "expiresIn": LIFE_SECS })).into_response()
}

fn picked_path(rules: &PathRules, body: Result<Bytes, BytesRejection>) -> Result<String, ApiError> {
    let body = object(body)?;
    let path = string_field(&body, "path")?;
    if path.contains('?') || !rules.takes_view_pass(path) {
        return Err(ApiError::bad_request("This path does not take a pass."));
    }
    Ok(path.to_string())
}
