//! Linux: permissions are file modes.

use std::fs::{self, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use crate::common::replace_file;

pub(crate) const HOME_VAR: &str = "HOME";

pub(crate) fn create_private_dir(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    fs::set_permissions(path, Permissions::from_mode(0o700))
}

pub(crate) fn write_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace_file(path, bytes, |tmp| {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(tmp)?;
        // The umask can only take bits away; set it exactly anyway, before anything is written.
        file.set_permissions(Permissions::from_mode(0o600))?;
        Ok(file)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::tmp_leftovers;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn new_dir_is_0700() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("data");
        create_private_dir(&sub).unwrap();
        assert_eq!(mode(&sub), 0o700);
    }

    #[test]
    fn existing_dir_is_reset_to_0700() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("data");
        fs::create_dir(&sub).unwrap();
        fs::set_permissions(&sub, Permissions::from_mode(0o755)).unwrap();
        create_private_dir(&sub).unwrap();
        assert_eq!(mode(&sub), 0o700);
    }

    #[test]
    fn file_is_0600() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("token");
        write_private_file(&f, b"secret").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"secret");
        assert_eq!(mode(&f), 0o600);
    }

    #[test]
    fn overwriting_keeps_0600() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("token");
        fs::write(&f, b"old").unwrap();
        fs::set_permissions(&f, Permissions::from_mode(0o644)).unwrap();
        write_private_file(&f, b"new").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"new");
        assert_eq!(mode(&f), 0o600);
        write_private_file(&f, b"newer").unwrap();
        assert_eq!(mode(&f), 0o600);
        assert!(tmp_leftovers(dir.path()).is_empty());
    }
}
