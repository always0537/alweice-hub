//! Random ids that are not secrets: picture ids and device ids.

/// 16 random bytes as 32 lowercase hexadecimal characters.
pub(crate) fn new_hex_id() -> String {
    rand::random::<[u8; 16]>()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
