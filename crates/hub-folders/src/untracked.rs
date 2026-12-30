use std::fs;
use std::io::Read;
use std::path::Path;

pub(crate) const FILE_LIMIT: usize = 1024 * 1024;

/// How far git looks for a zero byte to tell a binary file (`FIRST_FEW_BYTES` in its source).
const BINARY_WITHIN: usize = 8000;

pub(crate) enum Untracked {
    Text(Vec<u8>),
    Binary,
    TooLarge,
}

pub(crate) fn read(path: &Path) -> Option<Untracked> {
    let kind = fs::symlink_metadata(path).ok()?.file_type();
    if kind.is_symlink() {
        let target = fs::read_link(path).ok()?;
        return Some(Untracked::Text(
            target.to_string_lossy().into_owned().into(),
        ));
    }
    if !kind.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    let file = fs::File::open(path).ok()?;
    let limited = &mut file.take(FILE_LIMIT as u64 + 1);
    limited.read_to_end(&mut bytes).ok()?;
    Some(if bytes.len() > FILE_LIMIT {
        Untracked::TooLarge
    } else if bytes.iter().take(BINARY_WITHIN).any(|b| *b == 0) {
        Untracked::Binary
    } else {
        Untracked::Text(bytes)
    })
}

pub(crate) fn lines(text: &[u8]) -> Vec<&[u8]> {
    let mut lines: Vec<_> = text.split(|b| *b == b'\n').collect();
    if lines.last().is_some_and(|last| last.is_empty()) {
        lines.pop();
    }
    lines
}
