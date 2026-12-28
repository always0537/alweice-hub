use hub_base::paths::PathMatch::{Exact, Prefix};
use hub_base::paths::{Forward, PathMatch, PathRule, Upload};

use crate::edit::EDIT_PATH;
use crate::transfer::{FILE_PATH, PART_PATH};
use crate::upload::UPLOAD_PATH;
use crate::view::TEXT_PATH;

/// The rules of this part's paths.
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
        // The token the text is for is this core's only.
        upload(TEXT_PATH, Upload::Local),
        // Sent straight to the machine over its data link, never forwarded.
        upload(PART_PATH, Upload::Local),
        upload(FILE_PATH, Upload::Local),
    ]
}

/// The paths of this core alone. A file tab's link (`files/link`) is encrypted with this core's
/// key, whatever machine it names; an html preview's token is this core's, checked by this core
/// when the preview reads, and the text handed in for it is kept with it.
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
