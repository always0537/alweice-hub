use hub_base::paths::PathMatch::{Exact, Prefix};
use hub_base::paths::{Forward, PathMatch, PathRule, Upload};

use crate::edit::EDIT_PATH;
use crate::transfer::{FILE_PATH, PART_PATH};
use crate::upload::UPLOAD_PATH;
use crate::view::TEXT_PATH;

pub fn rules() -> Vec<PathRule> {
    let mut rules = Vec::new();
    rules.extend(uploads());
    rules.extend(refused());
    rules.extend(browser_only());
    rules.push(PathRule {
        policy: Some(crate::content::policy),
        ..PathRule::new(Exact("/api/files/raw"))
    });
    rules
}

fn uploads() -> [PathRule; 5] {
    let upload = |path, upload| PathRule {
        upload,
        ..PathRule::new(Exact(path))
    };
    [
        upload(UPLOAD_PATH, Upload::LocalAndForwarded),
        upload(EDIT_PATH, Upload::LocalAndForwarded),
        upload(TEXT_PATH, Upload::Local),
        upload(PART_PATH, Upload::Local),
        upload(FILE_PATH, Upload::Local),
    ]
}

fn refused() -> [PathRule; 6] {
    [
        Exact("/api/files/link"),
        Prefix("/api/files/link/"),
        Exact("/api/files/view-token"),
        Prefix("/api/files/view-token/"),
        Exact("/api/files/view-text"),
        Prefix("/api/files/view-text/"),
    ]
    .map(|path| forwarded(path, Forward::Refused))
}

fn browser_only() -> [PathRule; 2] {
    [Exact("/api/files"), Prefix("/api/files/")].map(|path| forwarded(path, Forward::BrowserOnly))
}

fn forwarded(path: PathMatch, forward: Forward) -> PathRule {
    PathRule {
        forward,
        ..PathRule::new(path)
    }
}

#[cfg(test)]
mod tests;
