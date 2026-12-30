pub(crate) mod read;
pub(crate) mod save;
pub(crate) mod text;

#[cfg(test)]
mod tests;

use encoding_rs::Encoding;

use hub_base::error::ApiError;

pub(crate) const EDIT_PATH: &str = "/api/files/edit";

const MAX_OPEN: u64 = 10 * 1024 * 1024;
const MAX_EDITED: u64 = 64 * 1024 * 1024;

fn check_encoding(name: &str) -> Result<(), ApiError> {
    match Encoding::for_label(name.as_bytes()) {
        Some(_) => Ok(()),
        None => Err(ApiError::bad_request("That encoding is not known.")),
    }
}
