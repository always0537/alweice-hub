pub mod files;
pub mod guard;
#[cfg(feature = "test-hooks")]
mod hooks;
pub mod http;
pub mod log;
pub mod paths;
mod probe;
pub mod runtime;
mod server;
mod stop;
pub mod time;
pub mod update;

pub use probe::{ForeignKind, HubInfo, PROBE_TIMEOUT, Probe, probe};
pub use runtime::{clean_runtime, ensure_runtime_copy};
pub use server::{RunningServer, STOP_HEADER, ServeError, ServeOptions, serve};
pub use stop::{StopResult, record_matches, stop_core};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Bumped only when the HTTP interface changes incompatibly.
pub const API: u32 = 1;

/// The version this build reports everywhere (`/api/hub`, `version`, `runtime/<version>/`).
pub fn version() -> &'static str {
    #[cfg(feature = "test-hooks")]
    if let Some(v) = hooks::version() {
        return v;
    }
    VERSION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_workspace_version() {
        assert_eq!(VERSION, "0.2.0");
        assert_eq!(version(), VERSION);
    }

    #[test]
    fn api_is_one() {
        assert_eq!(API, 1);
    }
}
