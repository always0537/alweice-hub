//! `POST /api/sessions/{id}/mail`: another Hub hands in a mail for a session of this one (PRD-57).

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use hub_base::body::{object, string_field};
use hub_base::caller::{Caller, launch_header};
use hub_base::error::ApiError;
use hub_base::paths::MAX_TEXT;
use serde_json::{Map, Value, json};
use ulid::Ulid;

use super::{InboxError, Mail};
use crate::MachinesState;

const MAIL_PATH: &str = "/api/sessions/{id}/mail";

pub(crate) fn routes() -> Router<MachinesState> {
    Router::new().route(MAIL_PATH, post(mail))
}

/// The mail in a body, with its id.
fn mail_of(body: &Map<String, Value>) -> Result<(Ulid, Mail), ApiError> {
    let id = Ulid::from_string(string_field(body, "id")?)
        .map_err(|_| ApiError::bad_request("\"id\" must be a ULID."))?;
    let from = body.get("from").cloned().unwrap_or_default();
    let from = serde_json::from_value(from).map_err(|_| {
        ApiError::bad_request(
            "\"from\" must have the strings \"session\", \"title\", \"agent\" and \"machine\".",
        )
    })?;
    let text = string_field(body, "text")?;
    if text.trim().is_empty() || text.len() > MAX_TEXT {
        return Err(ApiError::bad_request(
            "\"text\" must not be empty, and at most 64 KB.",
        ));
    }
    let text = text.to_string();
    Ok((id, Mail { from, text }))
}

/// `POST /api/sessions/{id}/mail` with `{"id":"<ULID>","from":{"session","title","agent",
/// "machine"},"text":"…"}`: another Hub hands in a mail of a session of its own (PRD-57 I5).
/// Answered `{}` once the agent was given it. An ended session is started first and is the
/// caller's then: the launch is in the answer, also when the agent did not get the mail after
/// all. Only with the token: a page must not make up who sent something. The same `id` again
/// within ten minutes gets the first answer.
async fn mail(
    State(state): State<MachinesState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if matches!(caller, Caller::Here) {
        return ApiError::token_required().into_response();
    }
    let (mail_id, mail) = match object(body).and_then(|body| mail_of(&body)) {
        Ok(mail) => mail,
        Err(e) => return e.into_response(),
    };
    let (messages, to) = (state.messages.clone(), id.clone());
    let deliver = || async move {
        match messages.inbox() {
            Ok(inbox) => inbox.deliver_as(&to, mail, caller).await,
            Err(e) => (Err(e), None),
        }
    };
    let delivered = state.received.once(mail_id, deliver).await;
    let (result, launch) = delivered.unwrap_or_else(|| {
        let failed = InboxError::Internal("handing a mail over failed".to_string());
        (Err(failed), None)
    });
    let answer = match result {
        Ok(()) => Json(json!({})).into_response(),
        Err(e) => e.into_response(&state.log, "deliver mail"),
    };
    (launch_header(&id, launch), answer).into_response()
}
