use hub_base::paths::PathMatch::{Exact, Prefix};
use hub_base::paths::{Forward, PathRule};

use crate::api::TRANSFERS_PATH;

/// The rules of the paths of the transfers: each machine's queue is its own (PRD-39 I11).
pub fn rules() -> Vec<PathRule> {
    [Exact(TRANSFERS_PATH), Prefix("/api/transfers/")]
        .map(|path| PathRule {
            forward: Forward::Refused,
            ..PathRule::new(path)
        })
        .to_vec()
}
