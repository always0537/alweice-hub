pub mod files;
pub mod log;
pub mod paths;
pub mod time;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Bumped only when the HTTP interface changes incompatibly.
pub const API: u32 = 1;

/// The version this build reports everywhere (`/api/hub`, `version`, `runtime/<version>/`).
pub fn version() -> &'static str {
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
