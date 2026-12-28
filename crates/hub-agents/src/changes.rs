use async_trait::async_trait;
use axum::http::StatusCode;

/// What adding or removing an agent means to the other parts, whose crates this one does not use.
#[async_trait]
pub trait AgentChanges: Send + Sync {
    /// Takes the agent off the list, with all the other parts keep of it.
    async fn removing(&self, id: &str) -> Result<(), ChangeError>;

    /// An agent was added.
    fn changed(&self);
}

/// Why an agent was not removed.
#[derive(Debug)]
pub enum ChangeError {
    /// Answered as it is.
    Refused {
        status: StatusCode,
        code: &'static str,
        message: String,
    },
    /// Logged, never shown to the user.
    Internal(String),
}
