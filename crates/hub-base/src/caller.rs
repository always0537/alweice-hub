//! Who asks something of a session (PRD-57): this Hub's own web app, or another Hub by the launch
//! it was given.

use std::convert::Infallible;
use std::fmt;

use axum::extract::FromRequestParts;
use axum::http::HeaderValue;
use axum::http::request::Parts;

use crate::auth::{Auth, same_secret, sha256_hex};

/// A launch on its way: `<session id>:<launch>` in the answer that gives it, `<launch>` alone in
/// the requests that show it.
pub const LAUNCH_HEADER: &str = "x-alweice-launch";

/// With a request that starts a session: the number of the list of tools the Hub that asks gives
/// it, which it sent before ([`Caller::Elsewhere`]).
pub const SERVICES_HEADER: &str = "x-alweice-services";

/// The secret one start or take-over gives the Hub that asked for it.
#[derive(Clone)]
pub struct Launch(String);

impl Launch {
    pub fn from_header(value: &str) -> Launch {
        Launch(value.to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// What others may see of it: its SHA-256.
    pub fn label(&self) -> String {
        sha256_hex(&self.0)
    }
}

/// By hand: a launch must never reach a log.
impl fmt::Debug for Launch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<hidden>")
    }
}

/// Who asks something of a session.
#[derive(Debug, Clone)]
pub enum Caller {
    /// This Hub's own web app.
    Here,
    /// Whoever holds the token: another Hub, or a program.
    Elsewhere {
        /// The launch it shows.
        launch: Option<Launch>,
        /// The number of the list of tools it gives a session it starts: the SHA-256 of the list.
        tools: Option<String>,
    },
}

impl<S: Send + Sync> FromRequestParts<S> for Caller {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Caller, Infallible> {
        let header = |name| parts.headers.get(name).and_then(|v| v.to_str().ok());
        Ok(match parts.extensions.get::<Auth>() {
            Some(Auth::Cookie { .. }) => Caller::Here,
            Some(Auth::Bearer) | None => Caller::Elsewhere {
                launch: header(LAUNCH_HEADER).map(Launch::from_header),
                tools: header(SERVICES_HEADER)
                    .filter(|number| is_sha256(number))
                    .map(str::to_string),
            },
        })
    }
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The header that gives the caller the `launch` it got of session `id`.
pub fn launch_header(id: &str, launch: Option<Launch>) -> Option<[(&'static str, HeaderValue); 1]> {
    launch
        .and_then(|l| HeaderValue::from_str(&format!("{id}:{}", l.as_str())).ok())
        .map(|value| [(LAUNCH_HEADER, value)])
}

pub const OWN: &str = "self";

#[derive(Debug, Clone)]
pub enum Owner {
    Here,
    Elsewhere {
        launch: Launch,
        tools: Option<String>,
    },
}

pub fn new_owner(caller: &Caller) -> Owner {
    match caller {
        Caller::Here => Owner::Here,
        Caller::Elsewhere { tools, .. } => Owner::Elsewhere {
            launch: Launch::from_header(&new_key()),
            tools: tools.clone(),
        },
    }
}

impl Owner {
    pub fn is(&self, caller: &Caller) -> bool {
        match (self, caller) {
            (Owner::Here, Caller::Here) => true,
            (
                Owner::Elsewhere { launch, .. },
                Caller::Elsewhere {
                    launch: Some(shown),
                    ..
                },
            ) => same_secret(launch.as_str(), shown.as_str()),
            _ => false,
        }
    }

    pub fn label(&self) -> String {
        match self {
            Owner::Here => OWN.to_string(),
            Owner::Elsewhere { launch, .. } => launch.label(),
        }
    }

    pub fn launch(&self) -> Option<Launch> {
        match self {
            Owner::Here => None,
            Owner::Elsewhere { launch, .. } => Some(launch.clone()),
        }
    }

    pub fn tools(&self) -> Option<&str> {
        match self {
            Owner::Here => None,
            Owner::Elsewhere { tools, .. } => tools.as_deref(),
        }
    }
}

pub fn new_key() -> String {
    rand::random::<[u8; 32]>()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
