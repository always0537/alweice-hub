//! The error body every non-2xx response carries:
//! `{"error": {"code": "NOT_FOUND", "message": "Not found."}}`. The web app shows `message` as is.
//! An error about one thing the web app names itself has it in `detail`, beside `message`.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hub_mask::mask;
use serde_json::json;

use crate::log::Log;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    /// Left out of the body when there is none.
    pub detail: Option<String>,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> ApiError {
        // A proxy in front of the core (Cloudflare Tunnel) puts its own page in place of the body
        // of these two. Something the core depends on failing is 424.
        debug_assert!(
            status != StatusCode::BAD_GATEWAY && status != StatusCode::GATEWAY_TIMEOUT,
            "{code}: {status} loses its body behind a proxy; use 424"
        );
        ApiError {
            status,
            code,
            message: message.into(),
            detail: None,
        }
    }

    pub fn with_detail(self, detail: impl Into<String>) -> ApiError {
        ApiError {
            detail: Some(detail.into()),
            ..self
        }
    }

    pub fn unauthorized() -> ApiError {
        Self::new(StatusCode::UNAUTHORIZED, "UNAUTHORIZED", "Sign in first.")
    }

    pub fn no_password() -> ApiError {
        Self::new(
            StatusCode::FORBIDDEN,
            "NO_PASSWORD",
            "Set a password first: run alweice-hub password set in a terminal.",
        )
    }

    pub fn wrong_password() -> ApiError {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "WRONG_PASSWORD",
            "Wrong password.",
        )
    }

    pub fn too_many_attempts() -> ApiError {
        Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "TOO_MANY_ATTEMPTS",
            "Too many attempts. Try again in a minute.",
        )
    }

    /// A request of a locked browser (PRD-27): only unlocking and signing in or out pass.
    pub fn locked() -> ApiError {
        Self::new(StatusCode::LOCKED, "LOCKED", "The Hub is locked.")
    }

    /// A route only a signed-in browser may use, called with the CLI's token.
    pub fn browser_only() -> ApiError {
        Self::new(
            StatusCode::FORBIDDEN,
            "BROWSER_ONLY",
            "This is only for a signed-in browser.",
        )
    }

    /// The fifth wrong password in a row on the lock screen: the sign-in is gone.
    pub fn unlock_signed_out() -> ApiError {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "UNLOCK_SIGNED_OUT",
            "Too many wrong passwords. You've been signed out.",
        )
    }

    /// A device of the device list (PRD-27) that is no longer signed in.
    pub fn device_gone() -> ApiError {
        Self::new(
            StatusCode::NOT_FOUND,
            "DEVICE_GONE",
            "That device is already signed out.",
        )
    }

    /// A push subscription (PRD-25) whose endpoint is not on one of the push services the
    /// core sends to.
    pub fn push_service_unknown() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "PUSH_SERVICE_UNKNOWN",
            "This browser's push service isn't supported.",
        )
    }

    /// The push service said a subscription is gone (404 or 410), now or before.
    pub fn push_subscription_gone() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "PUSH_SUBSCRIPTION_GONE",
            "The browser's subscription is no longer valid.",
        )
    }

    /// The test notification did not get through: no connection, a timeout, or an error other
    /// than 404 and 410. The subscription is saved.
    pub fn push_send_failed() -> ApiError {
        Self::new(
            StatusCode::FAILED_DEPENDENCY,
            "PUSH_SEND_FAILED",
            "Couldn't reach the push service.",
        )
    }

    /// A passkey cannot be used at the address of the request; `message` says why.
    pub fn passkey_unavailable(message: impl Into<String>) -> ApiError {
        Self::new(StatusCode::CONFLICT, "PASSKEY_UNAVAILABLE", message)
    }

    /// Adding a passkey later than a minute after signing in, without the password.
    pub fn password_required() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "PASSWORD_REQUIRED",
            "Enter your password to set up fingerprint unlock.",
        )
    }

    /// No passkey challenge of this sign-in is valid (none given, expired or used).
    pub fn passkey_expired() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "PASSKEY_EXPIRED",
            "That took too long. Try again.",
        )
    }

    /// A passkey registration that does not pass the checks.
    pub fn passkey_setup_failed() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "PASSKEY_INVALID",
            "Couldn't set up fingerprint unlock. Try again.",
        )
    }

    /// A passkey whose key is neither ES256 nor RS256.
    pub fn passkey_unsupported() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "PASSKEY_UNSUPPORTED",
            "This device's fingerprint unlock isn't supported.",
        )
    }

    /// Unlocking with a passkey on a device that has none.
    pub fn no_passkey() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "NO_PASSKEY",
            "Fingerprint unlock isn't set up on this device.",
        )
    }

    /// A passkey assertion that does not pass the checks.
    pub fn passkey_unlock_failed() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "PASSKEY_INVALID",
            "Couldn't verify it's you. Try again or use your password.",
        )
    }

    pub fn cross_site() -> ApiError {
        Self::new(
            StatusCode::FORBIDDEN,
            "CROSS_SITE",
            "Cross-site request refused.",
        )
    }

    /// A route only the CLI's token may use, called with a sign-in cookie.
    pub fn token_required() -> ApiError {
        Self::new(
            StatusCode::FORBIDDEN,
            "TOKEN_REQUIRED",
            "This action is only available from the command line.",
        )
    }

    /// This machine's update (PRD-35) is already running: `message` is the core's own line, or
    /// the line `update` printed when another install holds the install lock.
    pub fn update_running(message: impl Into<String>) -> ApiError {
        Self::new(StatusCode::CONFLICT, "UPDATE_RUNNING", message)
    }

    /// `update --background` did not start; `message` says why.
    pub fn update_start_failed(message: impl Into<String>) -> ApiError {
        Self::new(
            StatusCode::FAILED_DEPENDENCY,
            "UPDATE_START_FAILED",
            message,
        )
    }

    /// `POST /api/update` with neither this machine nor any other to update (PRD-35).
    pub fn nothing_to_update() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "NOTHING_TO_UPDATE",
            "Nothing to update.",
        )
    }

    pub fn bad_host() -> ApiError {
        Self::new(StatusCode::MISDIRECTED_REQUEST, "BAD_HOST", "Unknown host.")
    }

    pub fn bad_request(message: impl Into<String>) -> ApiError {
        Self::new(StatusCode::BAD_REQUEST, "BAD_REQUEST", message)
    }

    /// An agent whose status keeps it from signing in; `message` is that status's hint.
    pub fn cannot_sign_in(message: impl Into<String>) -> ApiError {
        Self::new(StatusCode::CONFLICT, "CANNOT_SIGN_IN", message)
    }

    /// A code for a sign-in that is over, was started again, or does not wait for one.
    pub fn sign_in_changed() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "SIGN_IN_CHANGED",
            "This sign-in is over or has moved on.",
        )
    }

    /// Something of the core's own failed, for a `why` the user can do something about; it may
    /// come from outside, and is masked.
    pub fn internal_because(why: &str) -> ApiError {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL", mask(why))
    }

    pub fn no_project(why: &str) -> ApiError {
        Self::new(StatusCode::CONFLICT, "NO_PROJECT", mask(why))
    }

    // The plugins (PRD-53). The web app has its own words for all but the messages of a job.

    /// A marketplace's address that is none the Hub downloads from.
    pub fn bad_url() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "BAD_URL",
            "Enter a Git address or a GitHub owner/repo.",
        )
    }

    pub fn url_has_secret() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "URL_HAS_SECRET",
            "Remove the password or token from the address.",
        )
    }

    pub fn marketplace_already_added() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "ALREADY_ADDED",
            "This marketplace is already added.",
        )
    }

    pub fn git_not_found() -> ApiError {
        Self::new(
            StatusCode::FAILED_DEPENDENCY,
            "GIT_NOT_FOUND",
            "Git isn't installed on this machine.",
        )
    }

    /// A marketplace whose plugins are installed: `names`, as `"jenkins, jira"`.
    pub fn plugins_installed(names: &str) -> ApiError {
        let message = format!("Remove these plugins first: {names}");
        Self::new(StatusCode::CONFLICT, "PLUGINS_INSTALLED", message).with_detail(names)
    }

    pub fn marketplace_busy() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "BUSY",
            "This marketplace is busy. Try again in a moment.",
        )
    }

    pub fn plugin_already_installed() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "ALREADY_INSTALLED",
            "This plugin is already installed.",
        )
    }

    /// The one installed is from another marketplace.
    pub fn plugin_same_name() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "SAME_NAME",
            "Another plugin with this name is installed.",
        )
    }

    /// Its user removed it, and it is not gone from every agent yet.
    pub fn plugin_removing() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "PLUGIN_REMOVING",
            "This plugin is being removed.",
        )
    }

    pub fn cant_install_plugin() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "CANT_INSTALL",
            "This plugin can't be installed.",
        )
    }

    pub fn no_plugin_update() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "NO_UPDATE",
            "There is no update for this plugin.",
        )
    }

    pub fn nothing_to_move() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "NOTHING_TO_MOVE",
            "There is nothing to move.",
        )
    }

    pub fn no_agents_for_plugin() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "NO_AGENTS",
            "No agent can take this plugin.",
        )
    }

    pub fn agent_cant_use_plugin() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "CANT_USE",
            "This agent can't use this plugin's MCP server.",
        )
    }

    pub fn plugin_outside() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "OUTSIDE",
            "This plugin was installed outside the Hub.",
        )
    }

    /// `hint` is what Agent settings says of it.
    pub fn agent_unavailable(hint: String) -> ApiError {
        Self::new(StatusCode::CONFLICT, "UNAVAILABLE", hint)
    }

    pub fn not_found() -> ApiError {
        Self::new(StatusCode::NOT_FOUND, "NOT_FOUND", "Not found.")
    }

    /// A machine id (PRD-33) that is not on the machine list; the forwarding, the machine
    /// routes and redeploying all answer with it.
    pub fn machine_not_found() -> ApiError {
        Self::new(
            StatusCode::NOT_FOUND,
            "MACHINE_NOT_FOUND",
            "That machine is not on the list.",
        )
    }

    // The forwarding to a machine (PRD-33): like the five below, the machine failing is 424, never
    // 502 or 504, whose body a proxy replaces, nor a 5xx without this body.

    pub fn machine_offline() -> ApiError {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "MACHINE_OFFLINE",
            "This machine is offline. Reconnect it first.",
        )
    }

    pub fn machine_incompatible() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "MACHINE_INCOMPATIBLE",
            "This machine runs a version of Alweice Hub that does not work with this one.",
        )
    }

    pub fn machine_unreachable() -> ApiError {
        Self::new(
            StatusCode::FAILED_DEPENDENCY,
            "MACHINE_UNREACHABLE",
            "Lost the connection to this machine.",
        )
    }

    /// A route of this Hub's own that the forwarding does not pass on (the events, stopping,
    /// signing in and the browser's devices).
    pub fn not_forwarded() -> ApiError {
        Self::new(
            StatusCode::NOT_FOUND,
            "NOT_FORWARDED",
            "This is not available on another machine.",
        )
    }

    // The transfers between machines (PRD-39 I11). The web app does not show the codes of the
    // three machine errors: it looks at the machine again and says what it finds.

    /// A transfer's plan that is not kept (any more): the web app plans it again.
    pub fn plan_gone() -> ApiError {
        Self::new(
            StatusCode::NOT_FOUND,
            "PLAN_GONE",
            "This plan is no longer kept. Plan the transfer again.",
        )
    }

    pub fn transfer_not_found() -> ApiError {
        Self::new(
            StatusCode::NOT_FOUND,
            "TRANSFER_NOT_FOUND",
            "This transfer is no longer listed.",
        )
    }

    /// Machine `id` is offline or updating.
    pub fn machine_unavailable(id: &str) -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "MACHINE_UNAVAILABLE",
            format!("Machine {id} can't be used now."),
        )
    }

    /// Machine `id` runs a Hub without the file transfers.
    pub fn machine_outdated(id: &str) -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "MACHINE_OUTDATED",
            format!("Machine {id} can't be used now."),
        )
    }

    /// [`ApiError::machine_incompatible`] naming the machine.
    pub fn machine_incompatible_id(id: &str) -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "MACHINE_INCOMPATIBLE",
            format!("Machine {id} can't be used now."),
        )
    }

    // The machine routes (PRD-33) and adding a machine share the five below. A failure out on
    // the remote side is 424 with this body, never 502 or 504, whose body a proxy replaces, nor
    // another 5xx: the web app takes those for the whole Hub being unreachable.

    /// A machine name that is not 1 to 40 characters once trimmed.
    pub fn invalid_name() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "INVALID_NAME",
            "A machine name is 1 to 40 characters.",
        )
    }

    /// A host key check (probe) that is not there: never made, expired, used, or another
    /// machine's.
    pub fn probe_expired() -> ApiError {
        Self::new(
            StatusCode::NOT_FOUND,
            "PROBE_EXPIRED",
            "That host key check has expired. Check the host key again.",
        )
    }

    pub fn unreachable() -> ApiError {
        Self::new(
            StatusCode::FAILED_DEPENDENCY,
            "UNREACHABLE",
            "Can't reach this machine.",
        )
    }

    pub fn timeout() -> ApiError {
        Self::new(
            StatusCode::FAILED_DEPENDENCY,
            "TIMEOUT",
            "This machine didn't answer in time.",
        )
    }

    /// No usable OpenSSH client on this computer.
    pub fn ssh_missing() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "SSH_MISSING",
            "This computer has no ssh. Install the OpenSSH client.",
        )
    }

    /// A target to add that is neither a `Host` of the ssh config nor `user@host[:port]`.
    pub fn invalid_target() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "INVALID_TARGET",
            "Enter an SSH host from your config or user@host[:port].",
        )
    }

    /// ssh could not check a host key it needs before the machine's own: a jump host's.
    pub fn host_key_unknown() -> ApiError {
        Self::new(
            StatusCode::FAILED_DEPENDENCY,
            "HOST_KEY_UNKNOWN",
            "The jump host's key is not trusted yet. Connect to it once with ssh in a terminal first.",
        )
    }

    /// The machine's host key is not the one the user checked.
    pub fn host_key_mismatch() -> ApiError {
        Self::new(
            StatusCode::FAILED_DEPENDENCY,
            "HOST_KEY_MISMATCH",
            "The host key changed since you checked it. Check it again.",
        )
    }

    /// The machine refused the hub's keys and the password.
    pub fn auth_failed() -> ApiError {
        Self::new(
            StatusCode::FAILED_DEPENDENCY,
            "AUTH_FAILED",
            "Wrong password, or this account doesn't accept it.",
        )
    }

    /// The same machine (`user@host:port` as the ssh config resolves it) is being added already.
    pub fn duplicate_job() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "DUPLICATE",
            "This machine is already being added.",
        )
    }

    // The ones below only end a job of adding a machine (`machine.add` `failed`); their status
    // is never sent.

    pub fn root_user() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "ROOT_USER",
            "Alweice Hub doesn't run as root. Use another account.",
        )
    }

    pub fn unsupported_os() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "UNSUPPORTED_OS",
            "This system isn't supported. Supported: Windows 11 24H2+ x64, Linux x86_64, Linux aarch64.",
        )
    }

    /// The hub being added is on the list already, as `name`.
    pub fn duplicate(name: &str) -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "DUPLICATE",
            format!("This Hub is already on the list as \"{name}\"."),
        )
    }

    /// The program a remote machine's hub runs is not the official release it says it is.
    pub fn unofficial_hub() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "UNOFFICIAL_HUB",
            "Alweice Hub on this machine isn't an official release.",
        )
    }

    /// Another program than the one the user was asked about runs on the machine by now.
    pub fn build_changed() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "BUILD_CHANGED",
            "The program on this machine changed. Reconnect to check it again.",
        )
    }

    /// The hub being added is the one answering.
    pub fn self_hub() -> ApiError {
        Self::new(
            StatusCode::CONFLICT,
            "SELF",
            "This is the Hub you're using now.",
        )
    }

    /// The user cancelled the job.
    pub fn cancelled() -> ApiError {
        Self::new(StatusCode::CONFLICT, "CANCELLED", "Cancelled.")
    }

    /// `log` is the install's log on the machine, when its output named one.
    pub fn install_failed(log: Option<&str>) -> ApiError {
        let message = match log {
            Some(log) => format!("Install failed on the machine. Log: {log}"),
            None => "Install failed on the machine.".to_string(),
        };
        Self::new(StatusCode::FAILED_DEPENDENCY, "INSTALL_FAILED", message)
    }

    /// Not in the API's list of common codes; `OPTIONS` (no CORS) and wrong methods get it.
    pub fn method_not_allowed() -> ApiError {
        Self::new(
            StatusCode::METHOD_NOT_ALLOWED,
            "METHOD_NOT_ALLOWED",
            "Method not allowed.",
        )
    }

    pub fn payload_too_large() -> ApiError {
        Self::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "PAYLOAD_TOO_LARGE",
            "Request too large.",
        )
    }

    /// An upload to `/api/attachments` of anything but a picture the agents take.
    pub fn not_a_picture() -> ApiError {
        Self::new(
            StatusCode::BAD_REQUEST,
            "NOT_A_PICTURE",
            "This is not a PNG, JPEG, GIF or WebP picture.",
        )
    }

    pub fn unsupported_media_type() -> ApiError {
        Self::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "UNSUPPORTED_MEDIA_TYPE",
            "Send JSON.",
        )
    }

    /// The caller writes the cause to the log.
    pub fn internal() -> ApiError {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL",
            "Something went wrong; see logs/core.log.",
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = json!({ "error": { "code": self.code, "message": self.message } });
        if let Some(detail) = self.detail {
            body["error"]["detail"] = json!(detail);
        }
        (self.status, axum::Json(body)).into_response()
    }
}

/// Logs what went wrong and returns the 500 to send. `context` and `err` must not hold secrets.
pub fn internal(log: &Log, context: &str, err: impl std::fmt::Display) -> ApiError {
    log.error(&format!("{context}: {err}"));
    ApiError::internal()
}
