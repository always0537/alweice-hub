use hub_base::paths::PathMatch::{Exact, Prefix};
use hub_base::paths::{Forward, PathRule};

use crate::api::TERMINALS_PATH;

pub fn rules() -> Vec<PathRule> {
    [Exact(TERMINALS_PATH), Prefix("/api/terminals/")]
        .map(|path| PathRule {
            forward: Forward::BrowserOnly,
            ..PathRule::new(path)
        })
        .to_vec()
}
