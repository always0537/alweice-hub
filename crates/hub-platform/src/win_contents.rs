//! Windows: `ReplaceFileW`, which keeps the ACL and the attributes of the file it replaces.

use std::fs::{self, File, Metadata};
use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_UNABLE_TO_MOVE_REPLACEMENT_2, HANDLE, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle, REPLACE_FILE_FLAGS, ReplaceFileW,
};
use windows::core::PCWSTR;

use crate::contents::{Swap, open_to_write, takes_no_file, write_new};
use crate::win::{create_private_file, rename_no_replace, wide_path};
use crate::{ReplacePaths, Replaced};

pub(crate) fn create_copy(path: &Path, _of: &Metadata) -> io::Result<File> {
    create_private_file(path)
}

pub(crate) fn swap_in(
    file: File,
    target: &Path,
    content: &[u8],
    paths: &ReplacePaths<'_>,
    unchanged: &dyn Fn() -> bool,
) -> io::Result<Swap> {
    if links(&file)? > 1 {
        // The other names would keep the old content.
        return Ok(Swap::InPlace(file));
    }
    match write_new(paths.temp, content, create_private_file, |_| {}) {
        Err(e) if takes_no_file(&e) => return Ok(Swap::InPlace(file)),
        other => other?,
    }
    drop(file);
    let replaced = if unchanged() {
        replace_with(target, paths, replace_file_w).map(|()| Replaced::Done)
    } else {
        Ok(Replaced::Changed)
    };
    if !matches!(replaced, Ok(Replaced::Done)) {
        let _ = fs::remove_file(paths.temp);
    }
    match replaced {
        // Replacing takes the right to delete the old file, which writing to it does not. Both
        // files still have their own names.
        Err(e) if is_code(&e, ERROR_ACCESS_DENIED) => open_to_write(target).map(Swap::InPlace),
        other => other.map(Swap::Done),
    }
}

/// How many names the file has.
fn links(file: &File) -> io::Result<u32> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open for as long as the call takes, and `info` is an out value.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info)? };
    Ok(info.nNumberOfLinks)
}

fn is_code(e: &io::Error, code: WIN32_ERROR) -> bool {
    e.raw_os_error() == Some(code.0 as i32)
}

/// Puts `paths.temp` at `target` with `replace` (`ReplaceFileW`, given so that tests can make it
/// fail half way).
fn replace_with(
    target: &Path,
    paths: &ReplacePaths<'_>,
    replace: impl FnOnce(&Path, &Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let done = replace(target, paths.temp, paths.aside);
    match &done {
        Ok(()) => {
            let _ = fs::remove_file(paths.aside);
        }
        // Of its failures only this one leaves the old file under the backup's name.
        Err(e) if is_code(e, ERROR_UNABLE_TO_MOVE_REPLACEMENT_2) => {
            if rename_no_replace(paths.aside, target).is_err() {
                // Under the name it has now it would be cleaned up as a leftover.
                let _ = rename_no_replace(paths.aside, paths.copy);
            }
        }
        Err(_) => {}
    }
    done
}

fn replace_file_w(target: &Path, new: &Path, backup: &Path) -> io::Result<()> {
    let (target, new, backup) = (wide_path(target), wide_path(new), wide_path(backup));
    // SAFETY: all three are NUL-terminated UTF-16 strings that outlive the call.
    unsafe {
        ReplaceFileW(
            PCWSTR(target.as_ptr()),
            PCWSTR(new.as_ptr()),
            PCWSTR(backup.as_ptr()),
            REPLACE_FILE_FLAGS(0),
            None,
            None,
        )
    }
    .map_err(io::Error::from)
}

#[cfg(test)]
mod tests;
