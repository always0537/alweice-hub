//! The pictures the user sends to agents (PRD-51), as files under `<data>/attachments/`. A
//! file's name is the picture's id: the SHA-256 of its content and its format, so the same
//! picture is kept once and an id can never name another file. `pictures::cleanup` drops the
//! ones not used for 30 days.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use hub_agent::session::{Picture, picture_media_type};
use sha2::{Digest, Sha256};

use crate::files::transfer::target::hex;
use crate::ids::new_hex_id;

pub(crate) mod api;

/// The folder under the data folder.
pub(crate) const DIR: &str = "attachments";

/// The most bytes one picture may have: as base64 it stays within the 5 MB an agent's API takes.
pub(crate) const MAX_BYTES: usize = 3_750_000;

/// The ending of a picture's id, told by how its content starts; `None` for anything that is not
/// a PNG, JPEG, GIF or WebP.
fn ending_of(content: &[u8]) -> Option<&'static str> {
    if content.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if content.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else if content.starts_with(b"GIF87a") || content.starts_with(b"GIF89a") {
        Some("gif")
    } else if content.starts_with(b"RIFF") && content.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else {
        None
    }
}

/// Starts the 30 days of a picture again. `NotFound` when it is gone.
fn touch(path: &Path) -> io::Result<()> {
    File::options()
        .write(true)
        .open(path)?
        .set_modified(SystemTime::now())
}

/// Keeps `content` in `dir` and returns its id; `None` when it is not a picture. Whole or not at
/// all: it is written beside its name first.
fn store(dir: &Path, content: &[u8]) -> io::Result<Option<String>> {
    let Some(ending) = ending_of(content) else {
        return Ok(None);
    };
    let id = format!("{}.{ending}", hex(&Sha256::digest(content)));
    let path = dir.join(&id);
    match touch(&path) {
        Ok(()) => return Ok(Some(id)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    fs::create_dir_all(dir)?;
    let part = dir.join(format!("{}.part", new_hex_id()));
    let written = File::create_new(&part)
        .and_then(|mut file| {
            file.write_all(content)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&part, &path));
    if let Err(e) = written {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    Ok(Some(id))
}

/// The picture `id` in `dir`, to send to an agent, and where it is; its 30 days start again.
/// `NotFound` when it is gone, and for an `id` that is not a picture's.
pub(crate) fn read(dir: &Path, id: &str) -> io::Result<(PathBuf, Picture)> {
    let media_type = picture_media_type(id).ok_or(io::ErrorKind::NotFound)?;
    let path = std::path::absolute(dir)?.join(id);
    touch(&path)?;
    let content = fs::read(&path)?;
    let picture = Picture {
        media_type,
        base64: BASE64.encode(content).into(),
    };
    Ok((path, picture))
}
