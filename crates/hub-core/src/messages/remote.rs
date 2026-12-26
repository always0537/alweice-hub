//! What this Hub asks the Hub of one of its machines about a session of its own there.

use std::time::Duration;

use axum::body::Bytes;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use hub_agent::session::Mail;
use serde_json::{Value, json};
use ulid::Ulid;

use super::{DELIVERED, MACHINE_OFFLINE, UNKNOWN, not_delivered};
use crate::agent_mcp::ToolOutcome;
use crate::machines::forward::{NotSent, Outgoing, Target, send_to};
use crate::machines::{MachineId, Machines, Route};
use crate::server::MESSAGE_BODY_LIMIT;
use crate::sessions::{LAUNCH_HEADER, SessionError};

/// Sends `method` `path` to `machine` with the launch this Hub has now for `session`, if any; the
/// answer, read whole.
async fn ask(
    machines: &Machines,
    machine: &MachineId,
    session: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Result<(StatusCode, Bytes), NotSent> {
    let mut extra = HeaderMap::new();
    if let Some(launch) = machines.launches().get(machine, session).await
        && let Ok(launch) = HeaderValue::from_str(&launch)
    {
        extra.insert(LAUNCH_HEADER, launch);
    }
    if body.is_some() {
        let json = HeaderValue::from_static("application/json");
        extra.insert(header::CONTENT_TYPE, json);
    }
    let to = match machines.route(machine) {
        Route::Up { base, host, token } => Target { base, host, token },
        gone => return Err(NotSent::Gone(gone)),
    };
    let out = Outgoing {
        method: &method,
        path,
        headers: &HeaderMap::new(),
        extra,
        body: body.map_or_else(Bytes::new, |body| body.to_string().into()),
    };
    let (parts, body) = send_to(machines, machine, to, None, &out)
        .await?
        .into_parts();
    let body = axum::body::to_bytes(body, MESSAGE_BODY_LIMIT)
        .await
        .map_err(|e| NotSent::Unreachable(e.to_string()))?;
    Ok((parts.status, body))
}

/// Hands `mail` to session `to` on `machine`, after whatever else this Hub starts or takes over
/// there. `wait` counts from its turn. In its own task: a caller that goes away must not lose the
/// launch of a session that was started for the mail.
pub(super) async fn hand_over(
    machines: Machines,
    machine: MachineId,
    to: &str,
    mail: Mail,
    wait: Duration,
) -> Result<ToolOutcome, SessionError> {
    let to = to.to_string();
    let task = tokio::spawn(async move {
        let _turn = machines.launches().turn(&machine, &to).await;
        let path = format!("/api/sessions/{to}/mail");
        let body = json!({"id": Ulid::new().to_string(), "from": mail.from, "text": mail.text});
        let asking = ask(&machines, &machine, &to, Method::POST, &path, Some(body));
        match tokio::time::timeout(wait, asking).await {
            Ok(answer) => outcome(answer),
            Err(_) => ToolOutcome::Err(UNKNOWN.to_string()),
        }
    });
    task.await
        .map_err(|e| SessionError::Internal(e.to_string()))
}

fn outcome(answer: Result<(StatusCode, Bytes), NotSent>) -> ToolOutcome {
    match answer {
        Ok((status, _)) if status.is_success() => ToolOutcome::Ok(DELIVERED.to_string()),
        Ok((status, body)) => {
            let body: Value = serde_json::from_slice(&body).unwrap_or_default();
            match body["error"]["message"].as_str() {
                Some(why) => not_delivered(why),
                None => not_delivered(&format!("the session's machine answered {status}.")),
            }
        }
        Err(NotSent::Unreachable(_)) => ToolOutcome::Err(UNKNOWN.to_string()),
        Err(_) => not_delivered(MACHINE_OFFLINE),
    }
}
