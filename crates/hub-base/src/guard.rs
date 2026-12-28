//! The checks every request passes before routing.

/// `/api` and everything under `/api/`.
pub fn is_api_path(path: &str) -> bool {
    path == "/api" || path.starts_with("/api/")
}
