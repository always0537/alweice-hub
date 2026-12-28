//! Changing a text file from the web app (PRD-40): `GET /api/files/edit` reads one as text to
//! edit ([`read`]), `PUT /api/files/edit` saves the edits ([`save`]).

pub(crate) mod read;
pub(crate) mod save;
pub(crate) mod text;

#[cfg(test)]
mod tests;

use encoding_rs::Encoding;

use hub_base::error::ApiError;

pub(crate) const EDIT_PATH: &str = "/api/files/edit";

/// The most a file may hold to be opened for editing.
const MAX_OPEN: u64 = 10 * 1024 * 1024;
/// The most a file being edited may grow to, and the most a save's body may hold.
const MAX_EDITED: u64 = 64 * 1024 * 1024;

/// `400 BAD_REQUEST` for a name that is not a WHATWG encoding label: `text::decode` would guess
/// instead.
fn check_encoding(name: &str) -> Result<(), ApiError> {
    match Encoding::for_label(name.as_bytes()) {
        Some(_) => Ok(()),
        None => Err(ApiError::bad_request("That encoding is not known.")),
    }
}
