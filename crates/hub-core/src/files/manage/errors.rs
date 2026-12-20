//! What went wrong with one item. A request about many items reports one of these per item; a
//! request about one item answers with it as its HTTP error.

use std::io;

use axum::http::StatusCode;
use serde_json::json;

use crate::error::ApiError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
pub(crate) enum ItemCode {
    ItemGone,
    InUse,
    PermissionDenied,
    DiskFull,
    PathLocked,
    NoTrash,
    SkippedNewConflict,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ItemError {
    pub code: ItemCode,
    pub message: String,
}

// Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
#[allow(dead_code)]
const SIZE_MISMATCH: &str = "The upload was not the size it said.";

impl ItemError {
    pub(crate) fn new(code: ItemCode, message: impl Into<String>) -> ItemError {
        ItemError {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn from_io(e: &io::Error) -> ItemError {
        if hub_platform::is_file_in_use(e) {
            return ItemError::new(ItemCode::InUse, "in use by another program");
        }
        match e.kind() {
            io::ErrorKind::NotFound => ItemError::gone(),
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
                ItemError::new(ItemCode::PermissionDenied, "permission denied")
            }
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => {
                ItemError::new(ItemCode::DiskFull, "disk is full")
            }
            _ => ItemError::new(ItemCode::Failed, e.to_string()),
        }
    }

    pub(crate) fn gone() -> ItemError {
        ItemError::new(ItemCode::ItemGone, "This item is no longer here.")
    }

    /// Something took the name after the work started (decision 16): it is left alone.
    // Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
    #[allow(dead_code)]
    pub(crate) fn skipped_new_conflict() -> ItemError {
        ItemError::new(
            ItemCode::SkippedNewConflict,
            "skipped: a new item with this name appeared",
        )
    }

    // Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
    #[allow(dead_code)]
    pub(crate) fn no_trash() -> ItemError {
        ItemError::new(
            ItemCode::NoTrash,
            "Can't move this to the trash here. Delete it forever?",
        )
    }

    // Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
    #[allow(dead_code)]
    pub(crate) fn size_mismatch() -> ItemError {
        ItemError::new(ItemCode::Failed, SIZE_MISMATCH)
    }

    // Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
    #[allow(dead_code)]
    pub(crate) fn is_size_mismatch(&self) -> bool {
        self.code == ItemCode::Failed && self.message == SIZE_MISMATCH
    }

    pub(crate) fn code_str(&self) -> &'static str {
        match self.code {
            ItemCode::ItemGone => "ITEM_GONE",
            ItemCode::InUse => "IN_USE",
            ItemCode::PermissionDenied => "PERMISSION_DENIED",
            ItemCode::DiskFull => "DISK_FULL",
            ItemCode::PathLocked => "PATH_LOCKED",
            ItemCode::NoTrash => "NO_TRASH",
            ItemCode::SkippedNewConflict => "SKIPPED_NEW_CONFLICT",
            ItemCode::Failed => "FAILED",
        }
    }

    pub(crate) fn status(&self) -> StatusCode {
        match self.code {
            ItemCode::ItemGone => StatusCode::NOT_FOUND,
            ItemCode::InUse | ItemCode::SkippedNewConflict => StatusCode::CONFLICT,
            ItemCode::PermissionDenied => StatusCode::BAD_REQUEST,
            ItemCode::DiskFull => StatusCode::INSUFFICIENT_STORAGE,
            ItemCode::PathLocked => StatusCode::FORBIDDEN,
            ItemCode::NoTrash | ItemCode::Failed => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub(crate) fn into_api(self) -> ApiError {
        ApiError::new(self.status(), self.code_str(), self.message)
    }

    // Used by the trash, copy and move, and upload routes (PRD38-S2 to S4).
    #[allow(dead_code)]
    pub(crate) fn to_json(&self) -> serde_json::Value {
        json!({"code": self.code_str(), "message": self.message})
    }
}

#[cfg(test)]
mod tests;
