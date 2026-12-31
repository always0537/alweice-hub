use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::{ReplacePaths, Replaced, os_contents as os};

pub(crate) enum Swap {
    Done(Replaced),
    InPlace(File),
}

pub(crate) fn replace_contents(
    target: &Path,
    content: &[u8],
    paths: &ReplacePaths<'_>,
    unchanged: &dyn Fn() -> bool,
) -> io::Result<Replaced> {
    // Swapping a file only asks its folder for permission: opening it is what finds a read-only
    // one.
    let file = open_to_write(target)?;
    match os::swap_in(file, target, content, paths, unchanged)? {
        Swap::Done(replaced) => Ok(replaced),
        Swap::InPlace(file) => write_in_place(file, content, paths, unchanged, &mut write_whole),
    }
}

pub(crate) fn open_to_write(target: &Path) -> io::Result<File> {
    File::options().read(true).write(true).open(target)
}

pub(crate) fn takes_no_file(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
    )
}

pub(crate) fn write_new(
    path: &Path,
    content: &[u8],
    create: impl FnOnce(&Path) -> io::Result<File>,
    finish: impl FnOnce(&File),
) -> io::Result<()> {
    let mut file = create(path)?;
    let written = file.write_all(content).and_then(|()| {
        finish(&file);
        file.sync_all()
    });
    drop(file);
    written.inspect_err(|_| {
        let _ = fs::remove_file(path);
    })
}

type WriteWith<'a> = &'a mut dyn FnMut(&mut File, &[u8]) -> io::Result<()>;

fn write_whole(file: &mut File, content: &[u8]) -> io::Result<()> {
    file.seek(SeekFrom::Start(0))?;
    file.write_all(content)?;
    file.set_len(content.len() as u64)?;
    file.sync_all()
}

fn write_in_place(
    mut file: File,
    content: &[u8],
    paths: &ReplacePaths<'_>,
    unchanged: &dyn Fn() -> bool,
    write: WriteWith<'_>,
) -> io::Result<Replaced> {
    let before = file.metadata()?;
    let mut old = Vec::new();
    file.read_to_end(&mut old)?;
    let copy_to = |path: &Path| write_new(path, &old, |p| os::create_copy(p, &before), |_| {});
    let copy = match copy_to(paths.copy) {
        Ok(()) => paths.copy,
        Err(e) if takes_no_file(&e) => {
            if let Some(folder) = paths.far_copy.parent() {
                fs::create_dir_all(folder)?;
            }
            copy_to(paths.far_copy)?;
            paths.far_copy
        }
        Err(e) => return Err(e),
    };
    if !unchanged() {
        let _ = fs::remove_file(copy);
        return Ok(Replaced::Changed);
    }
    let written = write(&mut file, content);
    if written.is_ok() || write(&mut file, &old).is_ok() {
        // Linux takes the setuid and setgid bits off a file that is written to.
        let _ = file.set_permissions(before.permissions());
        let _ = fs::remove_file(copy);
    }
    written.map(|()| Replaced::Done)
}

#[cfg(test)]
pub(crate) mod tests;
