use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use hub_agent_base::session::{Picture, picture_media_type};
use sha2::{Digest, Sha256};

use hub_base::ids::new_hex_id;
use hub_files::transfer::target::hex;

pub(crate) mod api;

pub(crate) const DIR: &str = "attachments";

/// As base64 it stays within the 5 MB an agent's API takes.
pub(crate) const MAX_BYTES: usize = 3_750_000;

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

fn touch(path: &Path) -> io::Result<()> {
    File::options()
        .write(true)
        .open(path)?
        .set_modified(SystemTime::now())
}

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
