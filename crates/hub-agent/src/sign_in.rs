//! Signing in to an agent's account with the agent's own CLI: what
//! [`crate::AgentKind::sign_in`] tells its caller while it runs, takes from it, and ends with.
//!
//! Nothing here is logged, and an error never carries what the CLI printed: that can hold a
//! sign-in link or a code.

use tokio::sync::mpsc;

/// The caller's side of one sign-in.
pub struct SignInIo {
    /// What the user has to do next, as it becomes known. The sign-in goes on when nobody
    /// listens any more.
    pub steps: mpsc::UnboundedSender<SignInStep>,
    /// The codes the user pasted. Dropping the sender does not end the sign-in.
    pub codes: mpsc::UnboundedReceiver<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInStep {
    /// Open `url` (always `https://`), sign in there, and send back the code it shows.
    PasteCode { url: String },
    /// Open `url` (always `https://`) and type `code` there; nothing has to come back.
    EnterCode { url: String, code: String },
    /// What was just sent is not a whole code (part of one, or something else); the CLI waits
    /// for another.
    IncompleteCode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInError {
    CliNotFound,
    /// The CLI could not be started, or the default account folder could not be made.
    Start,
    /// The CLI gave no link that can be used (in time).
    NoLink,
    /// The CLI ended without signing in after it was given a code.
    CodeRejected,
    /// The sign-in was refused or not completed on the web page.
    Refused,
    /// The CLI ended before that. `code` is `None` when a signal ended it.
    Ended {
        code: Option<i32>,
    },
}
