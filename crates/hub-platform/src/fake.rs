//! A platform for tests: a home folder of the test's choosing and plain files.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use crate::Platform;
use crate::common::{home_from, replace_file};

pub struct FakePlatform {
    home: Option<PathBuf>,
}

impl FakePlatform {
    pub fn new(home: impl Into<PathBuf>) -> FakePlatform {
        FakePlatform {
            home: Some(home.into()),
        }
    }

    /// `home_dir` fails as when the home folder variable is missing.
    pub fn without_home() -> FakePlatform {
        FakePlatform { home: None }
    }
}

impl Platform for FakePlatform {
    fn home_dir(&self) -> io::Result<PathBuf> {
        home_from(self.home.clone().map(PathBuf::into_os_string))
    }

    fn create_private_dir(&self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(path)
    }

    fn write_private_file(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        replace_file(path, bytes, |tmp| File::create_new(tmp))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::tmp_leftovers;

    #[test]
    fn home_is_what_the_test_gave() {
        assert_eq!(
            FakePlatform::new("/h").home_dir().unwrap(),
            PathBuf::from("/h")
        );
        assert_eq!(
            FakePlatform::without_home()
                .home_dir()
                .unwrap_err()
                .to_string(),
            "Cannot find the home folder."
        );
    }

    #[test]
    fn writes_and_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let p = FakePlatform::new(dir.path());
        let sub = dir.path().join("a").join("b");
        p.create_private_dir(&sub).unwrap();
        let f = sub.join("token");
        p.write_private_file(&f, b"one").unwrap();
        p.write_private_file(&f, b"two").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"two");
        assert!(tmp_leftovers(&sub).is_empty());
    }
}
