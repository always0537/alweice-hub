pub const NO_RETURN_FILE: &str = "no-return";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    Update,
    Restart,
}

impl StopReason {
    pub fn as_str(self) -> &'static str {
        match self {
            StopReason::Update => "update",
            StopReason::Restart => "restart",
        }
    }

    pub fn from_word(word: &str) -> Option<StopReason> {
        [StopReason::Update, StopReason::Restart]
            .into_iter()
            .find(|reason| reason.as_str() == word)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StopRequest {
    pub reason: Option<StopReason>,
}
