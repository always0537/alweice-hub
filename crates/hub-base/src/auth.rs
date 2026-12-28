//! How a request proves who it is.

use sha2::{Digest, Sha256};

pub fn sha256_hex(value: &str) -> String {
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Compares without stopping at the first difference.
pub fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// How the request proved who it is.
#[derive(Clone, Debug)]
pub enum Auth {
    Bearer,
    Cookie { id_hash: String },
}
