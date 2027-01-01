use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Extension, Json, Router};
use hub_base::auth::Auth;
use hub_base::body::{object, string_field};
use hub_base::error::ApiError;
use serde_json::{Map, Value};
use ulid::Ulid;

use super::{NOT_FOUND, NOT_HERE, PATH, ScriptAnswer, ScriptRequest, Scripts};

pub(crate) fn routes() -> Router<Scripts> {
    Router::new().route(PATH, post(ask))
}

fn with_token(auth: Option<Extension<Auth>>) -> Result<(), ApiError> {
    match auth {
        Some(Extension(Auth::Bearer)) => Ok(()),
        Some(Extension(Auth::Cookie { .. })) | None => Err(ApiError::token_required()),
    }
}

fn command_of(body: &Map<String, Value>) -> Option<Vec<String>> {
    let words = body.get("command")?.as_array()?.iter();
    let words: Option<Vec<String>> = words.map(|word| Some(word.as_str()?.to_string())).collect();
    words.filter(|words| !words.is_empty())
}

fn request_of(body: &Map<String, Value>) -> Result<ScriptRequest, ApiError> {
    let id = Ulid::from_string(string_field(body, "id")?)
        .map_err(|_| ApiError::bad_request("\"id\" must be a ULID."))?;
    let command = command_of(body).ok_or_else(|| {
        ApiError::bad_request("\"command\" must be a list of strings with at least one.")
    })?;
    let seconds = body.get("seconds").and_then(Value::as_u64);
    let seconds = seconds.filter(|seconds| *seconds > 0).ok_or_else(|| {
        ApiError::bad_request("\"seconds\" must be a whole number of at least 1.")
    })?;
    let ask = match body.get("ask") {
        None => false,
        Some(ask) => ask
            .as_bool()
            .ok_or_else(|| ApiError::bad_request("\"ask\" must be true or false."))?,
    };
    Ok(ScriptRequest {
        id: id.to_string(),
        command,
        cwd: string_field(body, "cwd")?.to_string(),
        agent_id: string_field(body, "agentId")?.to_string(),
        seconds,
        ask,
    })
}

async fn ask(
    State(scripts): State<Scripts>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Result<Json<ScriptAnswer>, ApiError> {
    with_token(auth)?;
    let request = request_of(&object(body)?)?;
    let answer = scripts.0.runs.ask(request).await;
    let not_found = |_| ApiError::new(StatusCode::NOT_FOUND, NOT_FOUND, NOT_HERE);
    answer.map(Json).map_err(not_found)
}
