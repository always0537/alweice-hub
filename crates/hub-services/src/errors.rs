//! What goes wrong with a service, and how the user is told.

use std::fmt;

use axum::http::StatusCode;
use hub_base::error::ApiError;

/// The most characters shown of what a service says itself.
const SAID_CHARS: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    HostNotFound,
    Failed,
    Tls,
    Proxy,
    Timeout,
    /// It answered with this `5xx`.
    Status(u16),
    Redirect,
    /// It speaks no version of MCP the Hub does.
    Version,
    /// Its answer makes no sense.
    Garbled,
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Reason::HostNotFound => "Its address could not be found.",
            Reason::Failed => "The connection failed.",
            Reason::Tls => "A secure connection could not be made.",
            Reason::Proxy => "The proxy did not work. Check HTTPS_PROXY.",
            Reason::Timeout => "It did not answer in time.",
            Reason::Status(status) => return write!(f, "It answered with error {status}."),
            Reason::Redirect => "It sent the Hub to another address.",
            Reason::Version => {
                "It uses a version this Hub does not know. Check for a newer Alweice Hub."
            }
            Reason::Garbled => "Its answer could not be read.",
        })
    }
}

/// The first of `texts` that says something, fit to show; `None` when none does. It comes from
/// outside: it may be shown to the user and the agents, but not logged.
pub(crate) fn said<'a>(texts: impl IntoIterator<Item = Option<&'a str>>) -> Option<String> {
    texts.into_iter().flatten().find_map(|text| {
        let plain: String = text
            .chars()
            .map(|c| if c.is_whitespace() { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        let short: String = plain.trim().chars().take(SAID_CHARS).collect();
        (!short.is_empty()).then_some(short)
    })
}

/// Some services end what they say with a full stop, others do not.
pub(crate) fn sentence(text: &str) -> String {
    let end = if text.ends_with('.') { "" } else { "." };
    format!("{text}{end}")
}

/// Why a tool could not be called, or may not have been.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceError {
    NotConnected,
    /// The sign-in no longer works; only the user can get another.
    SignInAgain,
    /// Nothing was done.
    Unreachable(Reason),
    /// The service said no, and this.
    Refused(String),
    /// It was asked, but nobody knows whether it did it.
    Unknown,
}

impl ServiceError {
    /// What the agent is told; `name` is the service's.
    pub fn message(&self, name: &str) -> String {
        match self {
            ServiceError::NotConnected => format!(
                "{name} is not connected. Ask the user to connect it in Alweice Hub, Settings, \
                 Services."
            ),
            ServiceError::SignInAgain => format!(
                "Alweice Hub has to be signed in to {name} again. Ask the user to do it in \
                 Settings, Services."
            ),
            ServiceError::Unreachable(reason) => format!("Could not reach {name}: {reason}"),
            ServiceError::Refused(why) => format!("{name} refused: {}", sentence(why)),
            ServiceError::Unknown => {
                "It is not known whether this was done. Check before trying again.".to_string()
            }
        }
    }
}

pub(crate) fn conflict(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "CONFLICT", message)
}

pub(crate) fn over() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "SIGN_IN_OVER",
        "This sign-in is over. Start it again.",
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SignInError {
    NoOrigin,
    /// The service lacks something the Hub needs.
    Unsupported,
    Unreachable(Reason),
    /// The service said no, and this.
    Refused(String),
    /// The service no longer knows the Hub by the name it registered with.
    Forgotten,
    NoClientId,
    UnknownClientId,
    /// The Hub waited long enough; it goes on by itself.
    Slow,
    /// The user said no at the service.
    Cancelled,
    /// Why the database did not do what it was asked; only for the log.
    Database(String),
}

impl SignInError {
    /// The answer to the browser; `name` is the service's.
    pub(crate) fn answer(&self, name: &str) -> ApiError {
        let failed =
            |message| ApiError::new(StatusCode::FAILED_DEPENDENCY, "SERVICE_FAILED", message);
        match self {
            SignInError::NoOrigin => {
                ApiError::bad_request("Open the Hub in a browser to connect a service.")
            }
            SignInError::Unsupported => ApiError::new(
                StatusCode::CONFLICT,
                "SERVICE_UNSUPPORTED",
                format!("This Hub can't sign in to {name}. Check for a newer Alweice Hub."),
            ),
            SignInError::Unreachable(reason @ Reason::Proxy) => {
                failed(format!("Could not reach {name}: {reason}"))
            }
            SignInError::Unreachable(reason) => failed(format!(
                "Could not reach {name}: {reason} Try again in a few minutes."
            )),
            SignInError::Forgotten => failed(format!(
                "{name} no longer knows this Hub. Try signing in again."
            )),
            SignInError::NoClientId => conflict("Enter the Client ID first."),
            SignInError::UnknownClientId => failed(format!("{name} does not know this Client ID.")),
            SignInError::Slow => failed(format!(
                "{name} is slow to answer. Wait a minute. If you are still not signed in, try \
                 again."
            )),
            SignInError::Cancelled => ApiError::new(
                StatusCode::CONFLICT,
                "SIGN_IN_CANCELLED",
                "You did not finish signing in. Try again when you are ready.",
            ),
            SignInError::Database(_) => ApiError::internal(),
            SignInError::Refused(why) => failed(format!(
                "{name} did not accept the sign-in: {} Try signing in again.",
                sentence(why)
            )),
        }
    }
}

#[cfg(test)]
mod tests;
