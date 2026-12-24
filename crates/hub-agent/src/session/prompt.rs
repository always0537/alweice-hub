//! What the user sends an agent, and the ids of the pictures in it.

/// The endings a picture's id may have, with the media type of each.
const FORMATS: [(&str, &str); 4] = [
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
];

/// The media type of the picture `id`; `None` when that is not a picture's id: the SHA-256 of
/// its content in lowercase hex, and one of the endings. An id that passes is safe in a path.
pub fn picture_media_type(id: &str) -> Option<&'static str> {
    let (hash, ending) = id.split_once('.')?;
    let is_hash = hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    FORMATS
        .iter()
        .find(|(format, _)| is_hash && *format == ending)
        .map(|(_, media_type)| *media_type)
}
