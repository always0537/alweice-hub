use std::fmt;

use axum::http::StatusCode;
use hub_base::error::ApiError;

const SAID_CHARS: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    HostNotFound,
    Failed,
    Tls,
    Proxy,
    Timeout,
    Status(u16),
    Redirect,
    Version,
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

/// It comes from outside: it may be shown to the user and the agents, but not logged.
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceError {
    NotConnected,
    SignInAgain,
    Unreachable(Reason),
    Refused { status: Option<u16>, said: String },
    Unknown,
}

impl ServiceError {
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
            ServiceError::Refused { said, .. } => format!("{name} refused: {}", sentence(said)),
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

fn not_accepted(name: &str, why: &str) -> String {
    let why = sentence(why);
    format!("{name} did not accept the sign-in: {why} Try signing in again.")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SignInError {
    NoOrigin,
    Unsupported,
    Unreachable(Reason),
    Refused(String),
    Forgotten,
    NoClientId,
    NoClientIdAndSecret,
    UnknownClientId,
    WrongClientIdOrSecret,
    Slow,
    Cancelled,
    Over,
    SamePerson(String),
    AnotherAddress,
    Database(String),
}

impl SignInError {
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
            SignInError::NoClientIdAndSecret => {
                conflict("Enter the Client ID and the client secret first.")
            }
            SignInError::UnknownClientId => failed(format!("{name} does not know this Client ID.")),
            SignInError::WrongClientIdOrSecret => failed(format!(
                "{name} does not accept this Client ID and client secret."
            )),
            SignInError::Slow => failed(format!(
                "{name} is slow to answer. Wait a minute. If you are still not signed in, try \
                 again."
            )),
            SignInError::Cancelled => ApiError::new(
                StatusCode::CONFLICT,
                "SIGN_IN_CANCELLED",
                "You did not finish signing in. Try again when you are ready.",
            ),
            SignInError::Over => over(),
            SignInError::SamePerson(account) => conflict(format!(
                "This is the same {name} account as {account}. Sign out on {name}'s own site, then \
                 connect again."
            )),
            SignInError::Database(_) => ApiError::internal(),
            SignInError::Refused(why) => failed(not_accepted(name, why)),
            SignInError::AnotherAddress => {
                failed(not_accepted(name, "The answer came from another address"))
            }
        }
    }
}

#[cfg(test)]
mod tests;
