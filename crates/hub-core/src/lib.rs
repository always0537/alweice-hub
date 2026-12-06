pub mod paths;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Bumped only when the HTTP interface changes incompatibly.
pub const API: u32 = 1;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_workspace_version() {
        assert_eq!(VERSION, "0.2.0");
    }

    #[test]
    fn api_is_one() {
        assert_eq!(API, 1);
    }
}

#[cfg(test)]
mod probe {
    #[test]
    fn ci_probe_fails() {
        assert_eq!(1, 2, "CI probe: this test must fail");
    }
}
