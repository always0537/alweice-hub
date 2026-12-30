use hub_base::paths::PathMatch::{Exact, Prefix};
use hub_base::paths::{Forward, PathRule};

use crate::api::TRANSFERS_PATH;

pub fn rules() -> Vec<PathRule> {
    [Exact(TRANSFERS_PATH), Prefix("/api/transfers/")]
        .map(|path| PathRule {
            forward: Forward::Refused,
            ..PathRule::new(path)
        })
        .to_vec()
}
