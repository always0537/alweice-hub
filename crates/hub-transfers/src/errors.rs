use axum::http::StatusCode;
use hub_base::error::ApiError;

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

pub(crate) fn machine_unavailable(id: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "MACHINE_UNAVAILABLE",
        format!("Machine {id} can't be used now."),
    )
}

pub(crate) fn machine_outdated(id: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "MACHINE_OUTDATED",
        format!("Machine {id} can't be used now."),
    )
}

pub(crate) fn machine_incompatible_id(id: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "MACHINE_INCOMPATIBLE",
        format!("Machine {id} can't be used now."),
    )
}
