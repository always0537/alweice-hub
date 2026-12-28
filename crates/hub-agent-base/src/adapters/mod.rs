//! What the adapters of several kinds share. The adapters are in crates of their own.

pub mod jsonrpc;
pub mod plugins;
pub mod project_files;
pub mod relative;
pub mod rfc3339;
pub mod sign_in;

#[cfg(any(test, feature = "testing"))]
pub mod testing;
