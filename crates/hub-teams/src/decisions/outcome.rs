use hub_agent_base::session::{AnsweredBy, ReportState, RequestOutcome};
use serde::Deserialize;
use serde_json::Value;

use crate::act::RequestClosed;
use crate::session::HandedBy;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Outcome {
    label: Option<String>,
    by: Option<AnsweredBy>,
    pub wakes: bool,
}

#[derive(Deserialize)]
struct KeptOutcome {
    label: Option<String>,
    by: Option<AnsweredBy>,
}

impl Outcome {
    pub(super) const NOT_KNOWN: Outcome = Outcome {
        label: None,
        by: None,
        wakes: false,
    };

    fn of_the_user(label: Option<String>, handed_by: Option<HandedBy>) -> Outcome {
        Outcome {
            label,
            by: Some(AnsweredBy::User),
            wakes: handed_by != Some(HandedBy::Hub),
        }
    }

    pub(super) fn heard(closed: &RequestClosed, handed_by: Option<HandedBy>) -> Option<Outcome> {
        match (closed.outcome, closed.by) {
            (_, Some(AnsweredBy::Lead)) => None,
            (RequestOutcome::Cancelled, _) => Some(Outcome::NOT_KNOWN),
            (RequestOutcome::Answered, _) => {
                Some(Outcome::of_the_user(closed.label.clone(), handed_by))
            }
        }
    }

    pub(super) fn kept(outcome: &Value) -> Option<Outcome> {
        match KeptOutcome::deserialize(outcome) {
            Ok(kept) if kept.by == Some(AnsweredBy::Lead) => None,
            Ok(kept) if kept.by.is_some() => {
                Some(Outcome::of_the_user(kept.label, Some(HandedBy::Lead)))
            }
            _ => Some(Outcome::NOT_KNOWN),
        }
    }

    pub(super) fn state(&self, request_id: &str) -> ReportState {
        ReportState::Answered {
            request_id: request_id.to_string(),
            label: self.label.clone(),
            by: self.by,
        }
    }
}
