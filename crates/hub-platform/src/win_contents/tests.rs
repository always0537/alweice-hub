use std::path::PathBuf;

use super::*;

struct Place {
    dir: tempfile::TempDir,
    target: PathBuf,
    temp: PathBuf,
    aside: PathBuf,
    copy: PathBuf,
}

impl Place {
    fn new() -> Place {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        let (target, temp, aside, copy) = (at("a.txt"), at("temp"), at("aside"), at("copy"));
        fs::write(&target, b"old").unwrap();
        fs::write(&temp, b"new").unwrap();
        Place {
            dir,
            target,
            temp,
            aside,
            copy,
        }
    }

    /// [`replace_with`], failing with 1177 after `meanwhile`: the old file is at `aside`.
    fn fail_half_way(&self, meanwhile: impl FnOnce()) -> io::Error {
        let paths = ReplacePaths {
            temp: &self.temp,
            aside: &self.aside,
            copy: &self.copy,
            far_copy: self.dir.path(),
        };
        replace_with(&self.target, &paths, |target, _, aside| {
            fs::rename(target, aside)?;
            meanwhile();
            Err(io::Error::from_raw_os_error(1177))
        })
        .unwrap_err()
    }
}

#[test]
fn an_old_file_moved_aside_gets_its_name_back() {
    let p = Place::new();
    let e = p.fail_half_way(|| {});
    assert_eq!(e.raw_os_error(), Some(1177));
    assert_eq!(fs::read(&p.target).unwrap(), b"old");
    assert!(!p.aside.exists());
    assert!(!p.copy.exists());
}

#[test]
fn an_old_file_that_cannot_go_back_is_kept_as_a_copy() {
    let p = Place::new();
    p.fail_half_way(|| fs::write(&p.target, b"someone else's").unwrap());
    assert_eq!(fs::read(&p.target).unwrap(), b"someone else's");
    assert_eq!(fs::read(&p.copy).unwrap(), b"old");
    assert!(!p.aside.exists());
}
