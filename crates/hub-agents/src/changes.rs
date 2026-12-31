use async_trait::async_trait;
use axum::http::StatusCode;

#[async_trait]
pub trait AgentChanges: Send + Sync {
    async fn removing(&self, id: &str) -> Result<(), ChangeError>;

    fn changed(&self);

    fn renamed(&self, _id: &str, _name: &str) {}
}

#[derive(Debug)]
pub enum ChangeError {
    Refused {
        status: StatusCode,
        code: &'static str,
        message: String,
    },
    Internal(String),
}
