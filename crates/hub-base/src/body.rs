use std::io;
use std::time::Duration;

use axum::BoxError;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::http::StatusCode;
use futures_util::{Stream, StreamExt};
use serde_json::{Map, Value};

use crate::error::ApiError;
use crate::paths::MAX_TEXT;

pub fn whole(body: Result<Bytes, BytesRejection>) -> Result<Bytes, ApiError> {
    body.map_err(|e| {
        if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
            ApiError::payload_too_large()
        } else {
            ApiError::bad_request("Could not read the request body.")
        }
    })
}

pub fn object(body: Result<Bytes, BytesRejection>) -> Result<Map<String, Value>, ApiError> {
    match serde_json::from_slice(&whole(body)?) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Err(ApiError::bad_request("The body must be a JSON object.")),
    }
}

fn fits(value: &Value) -> bool {
    match value {
        Value::String(text) => text.len() <= MAX_TEXT,
        Value::Array(values) => values.iter().all(fits),
        Value::Object(fields) => fields.values().all(fits),
        _ => true,
    }
}

pub fn check_texts<'a>(values: impl IntoIterator<Item = &'a Value>) -> Result<(), ApiError> {
    if values.into_iter().all(fits) {
        Ok(())
    } else {
        Err(ApiError::bad_request("A text can be at most 64 KB."))
    }
}

pub fn string_field<'a>(body: &'a Map<String, Value>, key: &str) -> Result<&'a str, ApiError> {
    body.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::bad_request(format!("\"{key}\" must be a string.")))
}

pub fn idle_limited<S, E>(
    data: S,
    idle: Duration,
    throttle: Option<u64>,
) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static
where
    S: Stream<Item = Result<Bytes, E>> + Unpin + Send + 'static,
    E: Into<BoxError>,
{
    let start = tokio::time::Instant::now();
    futures_util::stream::unfold(Some((data, 0u64)), move |state| async move {
        let (mut data, sent) = state?;
        let chunk = match tokio::time::timeout(idle, data.next()).await {
            Err(_) => {
                let e = io::Error::new(io::ErrorKind::TimedOut, "no data came for too long");
                return Some((Err(e), None));
            }
            Ok(None) => return None,
            Ok(Some(Err(e))) => return Some((Err(io::Error::other(e)), None)),
            Ok(Some(Ok(chunk))) => chunk,
        };
        let sent = sent + chunk.len() as u64;
        if let Some(rate) = throttle.filter(|r| *r > 0) {
            let due = Duration::from_secs_f64(sent as f64 / rate as f64);
            tokio::time::sleep_until(start + due).await;
        }
        Some((Ok(chunk), Some((data, sent))))
    })
}
