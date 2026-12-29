//! What the routes of the transfers refuse with (PRD-39 I11), besides what `hub_base::error` has.
//! The web app does not show the codes of the three machine errors: it looks at the machine again
//! and says what it finds.

use axum::http::StatusCode;
use hub_base::error::ApiError;

/// A transfer's plan that is not kept (any more): the web app plans it again.
pub(crate) fn plan_gone() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "PLAN_GONE",
        "This plan is no longer kept. Plan the transfer again.",
    )
}

pub(crate) fn transfer_not_found() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "TRANSFER_NOT_FOUND",
        "This transfer is no longer listed.",
    )
}

/// Machine `id` is offline or updating.
pub(crate) fn machine_unavailable(id: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "MACHINE_UNAVAILABLE",
        format!("Machine {id} can't be used now."),
    )
}

/// Machine `id` runs a Hub without the file transfers.
pub(crate) fn machine_outdated(id: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "MACHINE_OUTDATED",
        format!("Machine {id} can't be used now."),
    )
}

/// [`ApiError::machine_incompatible`] naming the machine.
pub(crate) fn machine_incompatible_id(id: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "MACHINE_INCOMPATIBLE",
        format!("Machine {id} can't be used now."),
    )
}
