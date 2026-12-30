use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hub_agent_base::session::{Mail, MailFrom, MailKind};
use hub_base::body::string_field;
use hub_base::caller::launch_header;
use hub_base::error::ApiError;
use serde_json::{Map, Value, json};

use super::{body_of, field, optional_text, with_token};
use crate::SessionsState;
use crate::sessions::{Caller, HandedBy, LeadAnswer, TeamMail};
use crate::sessions_api::may_talk;

const REPORT_PATH: &str = "/api/sessions/{id}/team/report";
const ANSWER_PATH: &str = "/api/sessions/{id}/team/answer";
const STOP_PATH: &str = "/api/sessions/{id}/team/stop";
const END_PATH: &str = "/api/sessions/{id}/team/end";
const ASK_USER_PATH: &str = "/api/sessions/{id}/team/ask-user";
const MAIL_PATH: &str = "/api/sessions/{id}/team/mail";
const READ_PATH: &str = "/api/sessions/{id}/team/read";

pub(super) fn routes() -> Router<SessionsState> {
    Router::new()
        .route(REPORT_PATH, get(report))
        .route(READ_PATH, post(read))
        .route(MAIL_PATH, post(mail))
        .route(ASK_USER_PATH, post(ask_user))
        .route(ANSWER_PATH, post(answer))
        .route(STOP_PATH, post(stop))
        .route(END_PATH, post(end))
}

async fn report(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
) -> Response {
    if let Err(e) = with_token(&caller) {
        return e.into_response();
    }
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.report(&id).await {
        Ok(report) => Json(report).into_response(),
        Err(e) => state.session_error("report of worker", e),
    }
}

async fn read(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let no: Result<u32, _> =
        body_of(&caller, body).and_then(|body| field(&body, "no", "\"no\" must be a number."));
    let no = match no {
        Ok(no) => no,
        Err(e) => return e.into_response(),
    };
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.read_report(&id, no.into()).await {
        Ok(()) => Json(json!({})).into_response(),
        Err(e) => state.session_error("read report", e),
    }
}

fn team_mail(body: &Map<String, Value>) -> Result<TeamMail, ApiError> {
    let id = string_field(body, "id")?;
    if id.is_empty() {
        return Err(ApiError::bad_request("\"id\" can't be empty."));
    }
    let mail: Mail = field(
        body,
        "mail",
        "\"mail\" must have \"from\", with the strings \"session\", \"title\", \"agent\" and \"machine\", and the string \"text\".",
    )?;
    Ok(TeamMail {
        id: id.to_string(),
        mail,
        wake: field(body, "wake", "\"wake\" must be true or false.")?,
        start: field(body, "start", "\"start\" must be true or false.")?,
    })
}

async fn mail(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let sent = match body_of(&caller, body).and_then(|body| team_mail(&body)) {
        Ok(sent) => sent,
        Err(e) => return e.into_response(),
    };
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    let (result, launch) = state.sessions.team_mail(&id, sent, caller).await;
    let answer = match result {
        Ok(status) => Json(status).into_response(),
        Err(e) => state.session_error("mail of a team", e),
    };
    (launch_header(&id, launch), answer).into_response()
}

async fn ask_user(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let fields = body_of(&caller, body).and_then(|body| {
        let request_id = string_field(&body, "requestId")?.to_string();
        let by: HandedBy = field(&body, "by", "\"by\" must be \"lead\" or \"hub\".")?;
        Ok((request_id, by, optional_text(&body, "note")?))
    });
    let (request_id, by, note) = match fields {
        Ok(fields) => fields,
        Err(e) => return e.into_response(),
    };
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state
        .sessions
        .hand_to_user(&id, &request_id, by, note)
        .await
    {
        Ok(()) => Json(json!({})).into_response(),
        Err(e) => state.session_error("hand request to the user", e),
    }
}

fn reason(body: &Map<String, Value>) -> Result<Option<Box<Mail>>, ApiError> {
    let text = string_field(body, "refuse")?;
    if text.trim().is_empty() {
        return Ok(None);
    }
    let from: MailFrom = field(
        body,
        "from",
        "\"from\" must have the strings \"session\", \"title\", \"agent\" and \"machine\".",
    )?;
    Ok(Some(Box::new(Mail {
        kind: Some(MailKind::Lead),
        ..Mail::new(from, text)
    })))
}

fn lead_answer(body: &Map<String, Value>) -> Result<LeadAnswer, ApiError> {
    let kinds = ["allow", "answers", "refuse"].map(|key| body.contains_key(key));
    match kinds {
        [true, false, false] if body["allow"] == true => Ok(LeadAnswer::Allow),
        [false, true, false] => field(
            body,
            "answers",
            "\"answers\" must be an object of string arrays.",
        )
        .map(LeadAnswer::Answers),
        [false, false, true] => reason(body).map(LeadAnswer::Refuse),
        _ => Err(ApiError::bad_request(
            "Send one of \"allow\": true, \"answers\" and \"refuse\".",
        )),
    }
}

async fn answer(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let fields = body_of(&caller, body).and_then(|body| {
        let request_id = string_field(&body, "requestId")?.to_string();
        Ok((request_id, lead_answer(&body)?))
    });
    let (request_id, given) = match fields {
        Ok(fields) => fields,
        Err(e) => return e.into_response(),
    };
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state
        .sessions
        .answer_for_lead(&id, &request_id, given)
        .await
    {
        Ok(()) => Json(json!({})).into_response(),
        Err(e) => state.session_error("answer for the lead", e),
    }
}

async fn stop(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(e) = body_of(&caller, body) {
        return e.into_response();
    }
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.stop_for_lead(&id).await {
        Ok(()) => (StatusCode::ACCEPTED, Json(json!({}))).into_response(),
        Err(e) => state.session_error("stop for the lead", e),
    }
}

async fn end(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(e) = body_of(&caller, body) {
        return e.into_response();
    }
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.end_for_lead(&id).await {
        Ok(()) => (StatusCode::ACCEPTED, Json(json!({}))).into_response(),
        Err(e) => state.session_error("end for the lead", e),
    }
}
