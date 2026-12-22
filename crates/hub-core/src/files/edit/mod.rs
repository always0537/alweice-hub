//! Changing a text file from the web app (PRD-40): `GET /api/files/edit` reads one as text to
//! edit ([`read`]).

pub(crate) mod read;
#[allow(dead_code)] // Saving, later in PRD40-S2a, uses the rest.
pub(crate) mod text;

use std::fs::File;
use std::io::{self, Read};

use axum::http::StatusCode;
use encoding_rs::Encoding;
use sha2::{Digest, Sha256};

use crate::error::ApiError;
use text::Eol;

pub(crate) const EDIT_PATH: &str = "/api/files/edit";

/// The most a file may hold to be opened for editing.
const MAX_OPEN: u64 = 10 * 1024 * 1024;
/// The most a file being edited may grow to, and the most a save's body may hold.
const MAX_EDITED: u64 = 64 * 1024 * 1024;

fn too_big() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "TOO_BIG",
        "This file is too big to edit.",
    )
}

/// `400 BAD_REQUEST` for a name that is not a WHATWG encoding label: `text::decode` would guess
/// instead.
fn check_encoding(name: &str) -> Result<(), ApiError> {
    match Encoding::for_label(name.as_bytes()) {
        Some(_) => Ok(()),
        None => Err(ApiError::bad_request("That encoding is not known.")),
    }
}

/// The whole file, or `None` once more than `limit` bytes came: it may be growing.
fn read_at_most(file: &mut File, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

/// SHA-256 as lowercase hex.
fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn eol_name(eol: Eol) -> &'static str {
    match eol {
        Eol::Lf => "lf",
        Eol::Crlf => "crlf",
    }
}
