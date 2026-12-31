use hub_base::paths::PathMatch::{Exact, Prefix, Segments};
use hub_base::paths::{Forward, PathRule};

use crate::api::TERMINALS_PATH;

pub fn rules() -> Vec<PathRule> {
    let browser_only = |path| PathRule {
        forward: Forward::BrowserOnly,
        ..PathRule::new(path)
    };
    vec![
        browser_only(Exact(TERMINALS_PATH)),
        browser_only(Prefix("/api/terminals/")),
        PathRule {
            socket: true,
            ..browser_only(Segments(&["api", "terminals", "*", "socket"]))
        },
    ]
}
