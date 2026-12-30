//! Never log what the CLI printed: it can hold a sign-in link or a code.

use tokio::sync::mpsc;

pub struct SignInIo {
    pub steps: mpsc::UnboundedSender<SignInStep>,
    pub codes: mpsc::UnboundedReceiver<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInStep {
    PasteCode { url: String },
    EnterCode { url: String, code: String },
    IncompleteCode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInError {
    CliNotFound,
    Start,
    NoLink,
    CodeRejected,
    Refused,
    Ended { code: Option<i32> },
}
