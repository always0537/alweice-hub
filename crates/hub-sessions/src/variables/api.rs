//! `/api/variables`: the list of the variables without their values, and one value at a time.
//!
//! Only for a browser ([`hub_base::auth::allow_browser`]). A name can have a `/` in it, so it is
//! always in the body.

use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use hub_base::auth::{Auth, allow_browser};
use hub_base::body::{object, string_field};
use hub_base::error::ApiError;
use serde_json::json;
use tower_http::set_header::SetResponseHeaderLayer;

use super::db;
use crate::SessionsState;
use crate::prompts::text_or_null;

pub(crate) const LIST_PATH: &str = "/api/variables";
pub(crate) const VALUE_PATH: &str = "/api/variables/value";
pub(crate) const REMOVE_PATH: &str = "/api/variables/remove";

const READING: &str = "read the agents' variables";

pub(crate) fn routes() -> Router<SessionsState> {
    Router::new()
        .route(LIST_PATH, get(list))
        .route(VALUE_PATH, post(value))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
}

/// One value: the shared one, or an agent's own.
struct Which {
    name: String,
    agent: Option<String>,
}

impl Which {
    fn parse(body: Result<Bytes, BytesRejection>) -> Result<Which, ApiError> {
        let mut body = object(body)?;
        Ok(Which {
            name: string_field(&body, "name")?.to_string(),
            agent: text_or_null(&mut body, "agent")?,
        })
    }
}

/// `GET /api/variables`: the [`Listing`](super::sync::Listing).
async fn list(
    State(state): State<SessionsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
) -> Response {
    if let Err(e) = allow_browser(auth.as_deref(), &headers) {
        return e.into_response();
    }
    match state.variables.list(&state).await {
        Ok(listing) => Json(listing).into_response(),
        Err(e) => state.internal(READING, e).into_response(),
    }
}

/// `POST /api/variables/value` with `{"name": "...", "agent": "<id>" | null}`: `{"value": "..."}`,
/// the shared value for `null`. An agent without a value of its own has none here, whatever it
/// gets from the shared one.
async fn value(
    State(state): State<SessionsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let which = allow_browser(auth.as_deref(), &headers).and_then(|()| Which::parse(body));
    let Which { name, agent } = match which {
        Ok(which) => which,
        Err(e) => return e.into_response(),
    };
    let found = state
        .db
        .call(move |c| db::value(c, &name, agent.as_deref()));
    match found.await {
        Ok(Some(value)) => Json(json!({ "value": value })).into_response(),
        Ok(None) => ApiError::new(
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
            "This variable has no such value.",
        )
        .into_response(),
        Err(e) => state.internal(READING, e).into_response(),
    }
}
