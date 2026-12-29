//! `/api/services*` (PRD-72), for a browser signed in here only ([`browser_sign_in`]): neither this
//! Hub's token nor another Hub may sign in to a service or out of it.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, post};
use axum::{Extension, Router};
use hub_base::auth::Auth;
use hub_base::error::ApiError;
use hub_base::lock::browser_sign_in;

use crate::ServicesState;

const CONNECT_PATH: &str = "/api/services/{id}/connect";
const CALLBACK_PATH: &str = "/api/services/callback";
const SIGN_IN_PATH: &str = "/api/services/{id}/sign-in";

pub(crate) fn routes() -> Router<ServicesState> {
    Router::new()
        .route(CONNECT_PATH, post(known))
        .route(CALLBACK_PATH, post(callback))
        .route(SIGN_IN_PATH, delete(known))
}

async fn callback(auth: Option<Extension<Auth>>) -> Response {
    match browser_sign_in(auth) {
        Ok(_) => ApiError::not_found().into_response(),
        Err(refused) => refused,
    }
}

async fn known(
    State(state): State<ServicesState>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<String>,
) -> Response {
    if let Err(refused) = browser_sign_in(auth) {
        return refused;
    }
    match state.services.slot(&id) {
        Some(slot) => ApiError::new(
            StatusCode::NOT_IMPLEMENTED,
            "NOT_YET",
            slot.service.name.as_str(),
        ),
        None => ApiError::not_found(),
    }
    .into_response()
}
