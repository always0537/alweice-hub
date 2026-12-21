//! Waiting for a machine a transfer cannot use now (I16).

/// The transfer was cancelled while it waited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cancelled;
