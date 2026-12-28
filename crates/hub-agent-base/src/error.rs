//! Why adding, renaming or removing an agent was refused. The messages are shown as they are by
//! the web app and the CLI.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentError {
    /// The kind asked for.
    UnknownKind(String),
    /// The kind's display name.
    DirNotSupported(String),
    DirNotAbsolute,
    /// The folder.
    DirNotFound(String),
    InvalidName,
    /// The folder, and the name of the agent that already uses it.
    DuplicateDir(String, String),
    /// The name asked for.
    DuplicateName(String),
    NotFound,
    /// The database failed; not shown to anyone, the caller logs it.
    Db(String),
}

/// What kind of HTTP answer an error becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorClass {
    BadRequest,
    Conflict,
    NotFound,
    Internal,
}

impl AgentError {
    pub fn code(&self) -> &'static str {
        match self {
            AgentError::UnknownKind(_) => "UNKNOWN_KIND",
            AgentError::DirNotSupported(_) => "DIR_NOT_SUPPORTED",
            AgentError::DirNotAbsolute => "DIR_NOT_ABSOLUTE",
            AgentError::DirNotFound(_) => "DIR_NOT_FOUND",
            AgentError::InvalidName => "INVALID_NAME",
            AgentError::DuplicateDir(..) => "DUPLICATE_DIR",
            AgentError::DuplicateName(_) => "DUPLICATE_NAME",
            AgentError::NotFound => "NOT_FOUND",
            AgentError::Db(_) => "INTERNAL",
        }
    }

    pub fn class(&self) -> ErrorClass {
        match self {
            AgentError::UnknownKind(_)
            | AgentError::DirNotSupported(_)
            | AgentError::DirNotAbsolute
            | AgentError::DirNotFound(_)
            | AgentError::InvalidName => ErrorClass::BadRequest,
            AgentError::DuplicateDir(..) | AgentError::DuplicateName(_) => ErrorClass::Conflict,
            AgentError::NotFound => ErrorClass::NotFound,
            AgentError::Db(_) => ErrorClass::Internal,
        }
    }
}

impl fmt::Display for AgentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AgentError::UnknownKind(kind) => write!(f, "Unknown agent type \"{kind}\"."),
            AgentError::DirNotSupported(kind_name) => {
                write!(f, "{kind_name} only supports its default folder.")
            }
            AgentError::DirNotAbsolute => f.write_str("Use a full path (or one starting with ~)."),
            AgentError::DirNotFound(dir) => write!(f, "Folder not found: {dir}"),
            AgentError::InvalidName => f.write_str("Name must be 1–40 characters."),
            AgentError::DuplicateDir(dir, name) => {
                write!(f, "{dir} is already registered as \"{name}\".")
            }
            AgentError::DuplicateName(name) => {
                write!(f, "An agent named \"{name}\" already exists.")
            }
            AgentError::NotFound => f.write_str("Agent not found."),
            AgentError::Db(e) => write!(f, "Database error: {e}"),
        }
    }
}

impl std::error::Error for AgentError {}
