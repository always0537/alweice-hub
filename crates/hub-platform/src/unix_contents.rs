//! Linux: a new file takes the old one's owner, mode and extended attributes, then its name.

use std::ffi::{CStr, CString};
use std::fs::{self, File, Metadata, Permissions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, fchown};
use std::path::Path;

use crate::contents::{Swap, takes_no_file, write_new};
use crate::{ReplacePaths, Replaced};

fn create_with_mode(path: &Path, mode: u32) -> io::Result<File> {
    File::options()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
}

/// Never open to more than the file it is a copy of. Its group and others get nothing: the copy
/// is this user's, whose group may be another.
pub(crate) fn create_copy(path: &Path, of: &Metadata) -> io::Result<File> {
    create_with_mode(path, of.mode() & 0o600)
}

pub(crate) fn swap_in(
    file: File,
    target: &Path,
    content: &[u8],
    paths: &ReplacePaths<'_>,
    unchanged: &dyn Fn() -> bool,
) -> io::Result<Swap> {
    let meta = file.metadata()?;
    if meta.nlink() > 1 {
        // The other names would keep the old content.
        return Ok(Swap::InPlace(file));
    }
    let mut alike = false;
    let made = write_new(
        paths.temp,
        content,
        |path| create_with_mode(path, 0o600),
        // After the content: writing takes setuid and `security.capability` off again.
        |temp| alike = make_alike(&file, &meta, temp).unwrap_or(false),
    );
    match made {
        Err(e) if takes_no_file(&e) => return Ok(Swap::InPlace(file)),
        other => other?,
    }
    let swapped = if !alike {
        Ok(Swap::InPlace(file))
    } else if !unchanged() {
        Ok(Swap::Done(Replaced::Changed))
    } else {
        match fs::rename(paths.temp, target) {
            Ok(()) => return Ok(Swap::Done(Replaced::Done)),
            // A file mounted by itself, as into a container.
            Err(e) if e.raw_os_error() == Some(libc::EBUSY) => Ok(Swap::InPlace(file)),
            Err(e) => Err(e),
        }
    };
    let _ = fs::remove_file(paths.temp);
    swapped
}

/// Gives `new` the owner, group, mode and extended attributes (ACLs are some of them) of `old`;
/// `false` when one of them did not stick.
fn make_alike(old: &File, meta: &Metadata, new: &File) -> io::Result<bool> {
    let is_now = |now: &Metadata| {
        (now.uid(), now.gid(), now.mode()) == (meta.uid(), meta.gid(), meta.mode())
    };
    let made = new.metadata()?;
    // The owner first: changing it takes the setuid and setgid bits off.
    if (made.uid(), made.gid()) != (meta.uid(), meta.gid()) {
        fchown(new, Some(meta.uid()), Some(meta.gid()))?;
    }
    new.set_permissions(Permissions::from_mode(meta.mode() & 0o7777))?;
    copy_attributes(old, new)?;
    // Setgid is dropped without an error for a group this user is not in.
    Ok(is_now(&new.metadata()?))
}

fn copy_attributes(old: &File, new: &File) -> io::Result<()> {
    let wanted = attribute_names(old)?;
    // The folder's default ACL may have given the new file one the old one does not have.
    for extra in attribute_names(new)?.iter().filter(|n| !wanted.contains(n)) {
        // SAFETY: the descriptor is open and the name is NUL-terminated.
        if unsafe { libc::fremovexattr(new.as_raw_fd(), extra.as_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    for name in &wanted {
        let value = attribute(old, name)?;
        // One the system sets by itself (an SELinux label) may be right already, and this user
        // may not be allowed to set it.
        if attribute(new, name).is_ok_and(|has| has == value) {
            continue;
        }
        let (fd, bytes) = (new.as_raw_fd(), value.as_ptr().cast());
        // SAFETY: as above, and `bytes` points to `value.len()` bytes.
        if unsafe { libc::fsetxattr(fd, name.as_ptr(), bytes, value.len(), 0) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn attribute_names(file: &File) -> io::Result<Vec<CString>> {
    let list = sized(|buf, len| {
        // SAFETY: `buf` has room for `len` bytes, or `len` is 0 to ask for the size.
        unsafe { libc::flistxattr(file.as_raw_fd(), buf.cast(), len) }
    });
    match list {
        Ok(list) => Ok(list
            .split_inclusive(|b| *b == 0)
            .filter_map(|name| CStr::from_bytes_with_nul(name).ok())
            .map(CStr::to_owned)
            .collect()),
        // A file system without attributes.
        Err(e) if e.raw_os_error() == Some(libc::EOPNOTSUPP) => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn attribute(file: &File, name: &CStr) -> io::Result<Vec<u8>> {
    sized(|buf, len| {
        // SAFETY: as in `attribute_names`; the name is NUL-terminated.
        unsafe { libc::fgetxattr(file.as_raw_fd(), name.as_ptr(), buf.cast(), len) }
    })
}

/// Asks `read` for the size, then for that many bytes.
fn sized(read: impl Fn(*mut u8, usize) -> isize) -> io::Result<Vec<u8>> {
    let checked = |n: isize| usize::try_from(n).map_err(|_| io::Error::last_os_error());
    let mut buf = vec![0; checked(read(std::ptr::null_mut(), 0))?];
    if !buf.is_empty() {
        let filled = checked(read(buf.as_mut_ptr(), buf.len()))?;
        buf.truncate(filled);
    }
    Ok(buf)
}
