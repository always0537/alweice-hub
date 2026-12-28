//! What the plugin routes refuse with, and why jobs fail. The web app has its own words for all
//! but the messages of a job.

use axum::http::StatusCode;
use hub_agent_base::quota::mask;
use hub_base::error::ApiError;

/// Something of the core's own failed, for a `why` the user can do something about; it may
/// come from outside, and is masked.
pub(crate) fn internal_because(why: &str) -> ApiError {
    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL", mask(why))
}

pub(crate) fn no_project(why: &str) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "NO_PROJECT", mask(why))
}

/// A marketplace's address that is none the Hub downloads from.
pub(crate) fn bad_url() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "BAD_URL",
        "Enter a Git address or a GitHub owner/repo.",
    )
}

pub(crate) fn url_has_secret() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "URL_HAS_SECRET",
        "Remove the password or token from the address.",
    )
}

pub(crate) fn marketplace_already_added() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "ALREADY_ADDED",
        "This marketplace is already added.",
    )
}

/// A marketplace whose plugins are installed: `names`, as `"jenkins, jira"`.
pub(crate) fn plugins_installed(names: &str) -> ApiError {
    let message = format!("Remove these plugins first: {names}");
    ApiError::new(StatusCode::CONFLICT, "PLUGINS_INSTALLED", message).with_detail(names)
}

pub(crate) fn marketplace_busy() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "BUSY",
        "This marketplace is busy. Try again in a moment.",
    )
}

pub(crate) fn plugin_already_installed() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "ALREADY_INSTALLED",
        "This plugin is already installed.",
    )
}

/// The one installed is from another marketplace.
pub(crate) fn plugin_same_name() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "SAME_NAME",
        "Another plugin with this name is installed.",
    )
}

/// Its user removed it, and it is not gone from every agent yet.
pub(crate) fn plugin_removing() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "PLUGIN_REMOVING",
        "This plugin is being removed.",
    )
}

pub(crate) fn cant_install_plugin() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "CANT_INSTALL",
        "This plugin can't be installed.",
    )
}

pub(crate) fn no_plugin_update() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "NO_UPDATE",
        "There is no update for this plugin.",
    )
}

pub(crate) fn nothing_to_move() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "NOTHING_TO_MOVE",
        "There is nothing to move.",
    )
}

pub(crate) fn no_agents_for_plugin() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "NO_AGENTS",
        "No agent can take this plugin.",
    )
}

pub(crate) fn agent_cant_use_plugin() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "CANT_USE",
        "This agent can't use this plugin's MCP server.",
    )
}

pub(crate) fn plugin_outside() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "OUTSIDE",
        "This plugin was installed outside the Hub.",
    )
}

/// `hint` is what Agent settings says of it.
pub(crate) fn agent_unavailable(hint: String) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "UNAVAILABLE", hint)
}

/// The core is stopping.
pub(crate) fn shutting_down() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "SHUTTING_DOWN",
        "Alweice Hub is shutting down.",
    )
}

pub(crate) fn session_not_found() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "SESSION_NOT_FOUND",
        "Session not found.",
    )
}
