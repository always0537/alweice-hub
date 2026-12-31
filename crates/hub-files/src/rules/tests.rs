use axum::http::Method;
use hub_base::guard::is_api_path;
use hub_base::lock::allowed_while_locked;

use crate::manage::mkdir::MKDIR_PATH;
use crate::manage::rename::RENAME_PATH;

#[test]
fn nothing_is_made_or_renamed_while_locked() {
    for path in [MKDIR_PATH, RENAME_PATH] {
        assert!(is_api_path(path), "{path}");
        assert!(!allowed_while_locked(&Method::POST, path), "{path}");
    }
}
