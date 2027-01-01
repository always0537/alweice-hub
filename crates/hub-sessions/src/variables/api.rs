//! A variable's name can have a `/` in it, so it is always in the body.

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
use serde::Serialize;
use serde_json::{Value, json};
use tower_http::set_header::SetResponseHeaderLayer;

use super::db::{self, NewValue};
use super::sync::{Failed, Listing, Turn};
use crate::SessionsState;
use crate::prompts::text_or_null;

pub(crate) const LIST_PATH: &str = "/api/variables";
pub(crate) const VALUE_PATH: &str = "/api/variables/value";
pub(crate) const REMOVE_PATH: &str = "/api/variables/remove";

const READING: &str = "read the agents' variables";
const SAVING: &str = "save the agents' variables";
const DELETING: &str = "delete a variable of the agents";

/// The most UTF-16 units of a name and its value: Windows takes 32,767 for one variable.
const MAX_UNITS: usize = 32_000;

pub(crate) fn routes() -> Router<SessionsState> {
    Router::new()
        .route(LIST_PATH, get(list).put(set))
        .route(VALUE_PATH, post(value))
        .route(REMOVE_PATH, post(remove))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
}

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

fn parse_set(body: Result<Bytes, BytesRejection>) -> Result<Vec<NewValue>, ApiError> {
    let Some(Value::Array(set)) = object(body)?.remove("set") else {
        return Err(ApiError::bad_request("\"set\" must be a list."));
    };
    let parsed = set.into_iter().map(|item| {
        let Value::Object(mut item) = item else {
            return Err(ApiError::bad_request("\"set\" must hold objects."));
        };
        Ok(NewValue {
            name: string_field(&item, "name")?.to_string(),
            value: string_field(&item, "value")?.to_string(),
            agent: text_or_null(&mut item, "agent")?,
        })
    });
    let set = parsed.collect::<Result<Vec<_>, _>>()?;
    set.iter().try_for_each(check)?;
    Ok(set)
}

pub(super) fn check(new: &NewValue) -> Result<(), ApiError> {
    let bad = |code, message| Err(ApiError::new(StatusCode::BAD_REQUEST, code, message));
    let NewValue { name, value, .. } = new;
    if name.is_empty() || name.contains(['=', '\n', '\r', '\0']) {
        let why = "a name can't be empty or have \"=\" or a line break in it";
        return bad("BAD_NAME", why);
    }
    let units = name.encode_utf16().count() + value.encode_utf16().count();
    if value.contains('\0') || units > MAX_UNITS {
        let why = "a name and its value can be 32,000 characters at most, without NUL";
        return bad("BAD_VALUE", why);
    }
    Ok(())
}

async fn set(
    State(state): State<SessionsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let new = allow_browser(auth.as_deref(), &headers).and_then(|()| parse_set(body));
    let new = match new {
        Ok(new) => new,
        Err(e) => return e.into_response(),
    };
    if new.is_empty() {
        return list(State(state), auth, headers).await;
    }
    // A task of its own: this handler is dropped when the browser goes away, while the writing
    // must go on.
    let state_there = state.clone();
    match tokio::spawn(async move { set_in_turn(&state_there, new).await }).await {
        Ok(Ok(listing)) => Json(listing).into_response(),
        Ok(Err(refused)) => refused,
        Err(_) => state.internal(SAVING, "it panicked").into_response(),
    }
}

async fn set_in_turn(state: &SessionsState, new: Vec<NewValue>) -> Result<Listing, Response> {
    let internal = |e: String| state.internal(SAVING, e).into_response();
    let turn = Turn::take(state).await.map_err(internal)?;
    let kinds = state.kinds.clone();
    state
        .with_db(SAVING, move |c| db::set(c, &kinds, &new))
        .await?;
    let synced = turn.sync().await;
    let listing = turn.tell(true).await;
    synced.and(listing).map_err(internal)
}

#[derive(Serialize)]
struct Removed {
    failed: Vec<Failed>,
    #[serde(flatten)]
    listing: Listing,
}

async fn remove(
    State(state): State<SessionsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let which = allow_browser(auth.as_deref(), &headers).and_then(|()| Which::parse(body));
    let which = match which {
        Ok(which) => which,
        Err(e) => return e.into_response(),
    };
    let state_there = state.clone();
    match tokio::spawn(async move { remove_in_turn(&state_there, which).await }).await {
        Ok(Ok(removed)) => Json(removed).into_response(),
        Ok(Err(e)) => state.internal(DELETING, e).into_response(),
        Err(_) => state.internal(DELETING, "it panicked").into_response(),
    }
}

async fn remove_in_turn(state: &SessionsState, which: Which) -> Result<Removed, String> {
    let turn = Turn::take(state).await?;
    let removal = turn.remove(which.name, which.agent).await?;
    let listing = turn.tell(removal.deleted).await?;
    Ok(Removed {
        failed: removal.failed,
        listing,
    })
}

#[cfg(test)]
mod tests;
