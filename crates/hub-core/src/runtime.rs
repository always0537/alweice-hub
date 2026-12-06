//! `<dataDir>/runtime/<version>/`: the copy of the executables the core and the login item run,
//! so the npm package's own files are never in use (Windows locks running executables, which
//! would make `npm i -g` fail).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use hub_platform::Platform;

use crate::version;

const TMP_PREFIX: &str = ".tmp-";

/// A `.tmp-*` folder older than this is left over from a copy that died.
pub const TMP_MAX_AGE: Duration = Duration::from_secs(60 * 60);

pub fn runtime_root(data_dir: &Path) -> PathBuf {
    data_dir.join("runtime")
}

/// `runtime/<version>/` of this build.
pub fn version_dir(data_dir: &Path) -> PathBuf {
    runtime_root(data_dir).join(version())
}

/// Makes sure `runtime/<version>/` holds this build's executables and returns that folder. An
/// existing folder is reused. The copy goes to a temporary folder first and is renamed into
/// place, so a half-made copy is never used.
pub fn ensure_runtime_copy(platform: &Platform, data_dir: &Path) -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let source = exe
        .parent()
        .ok_or_else(|| io::Error::other("the executable has no folder"))?;
    ensure_runtime_copy_from(platform, data_dir, source)
}

fn copy_checked(from: &Path, to: &Path) -> io::Result<()> {
    fs::copy(from, to)?;
    let want = fs::metadata(from)?.len();
    let got = fs::metadata(to)?.len();
    if want != got {
        return Err(io::Error::other(format!(
            "{} has {got} bytes instead of {want}",
            to.display()
        )));
    }
    Ok(())
}

/// `ensure_runtime_copy` with the source folder given.
pub fn ensure_runtime_copy_from(
    platform: &Platform,
    data_dir: &Path,
    source: &Path,
) -> io::Result<PathBuf> {
    let target = version_dir(data_dir);
    if target.is_dir() {
        return Ok(target);
    }
    let root = runtime_root(data_dir);
    let tmp = root.join(format!("{TMP_PREFIX}{}-{}", version(), std::process::id()));
    let mut names = vec![platform.paths.cli_exe_name()];
    let background = platform.paths.background_exe_name();
    if !names.contains(&background) {
        names.push(background);
    }

    let copy = || -> io::Result<()> {
        fs::create_dir_all(&tmp)?;
        for name in &names {
            copy_checked(&source.join(name), &tmp.join(name))?;
        }
        Ok(())
    };
    if let Err(e) = copy() {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e);
    }
    match fs::rename(&tmp, &target) {
        Ok(()) => Ok(target),
        // Another process finished the same copy first.
        Err(_) if target.is_dir() => {
            let _ = fs::remove_dir_all(&tmp);
            Ok(target)
        }
        Err(e) => {
            let _ = fs::remove_dir_all(&tmp);
            Err(e)
        }
    }
}

fn canonical(p: &Path) -> PathBuf {
    fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Path::starts_with on the paths as given and on their canonical forms: OS process lists may
/// differ from paths built here in case or symlinks.
pub fn is_under(path: &Path, dir: &Path, canonical_dir: &Path) -> bool {
    path.starts_with(dir) || canonical(path).starts_with(canonical_dir)
}

/// Deletes the version folders under `runtime/` that nothing uses: keeps this version, the one
/// `keep_extra` (the login item's executable) is in, and every one a running process of this
/// user executes from; deletes `.tmp-*` folders older than an hour. Failures are ignored.
pub fn clean_runtime(platform: &Platform, data_dir: &Path, keep_extra: Option<&Path>) {
    clean_runtime_at(
        platform,
        data_dir,
        keep_extra,
        SystemTime::now(),
        TMP_MAX_AGE,
    );
}

/// `clean_runtime` with the current time and the `.tmp-*` age limit given.
pub fn clean_runtime_at(
    platform: &Platform,
    data_dir: &Path,
    keep_extra: Option<&Path>,
    now: SystemTime,
    tmp_max_age: Duration,
) {
    let root = runtime_root(data_dir);
    let Ok(entries) = fs::read_dir(&root) else {
        return;
    };
    // Linux lets a running executable be deleted, so the process list must be read first. It
    // always holds this process, so an empty list means it could not be read: then no version
    // folder is known to be unused.
    let in_use = platform.processes.exe_paths();
    let list_readable = !in_use.is_empty();
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let dir = entry.path();
        if name.starts_with(TMP_PREFIX) {
            let old = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age > tmp_max_age);
            if old {
                let _ = fs::remove_dir_all(&dir);
            }
            continue;
        }
        if name == version() || !list_readable {
            continue;
        }
        let canonical_dir = canonical(&dir);
        let kept = keep_extra.is_some_and(|k| is_under(k, &dir, &canonical_dir))
            || in_use.iter().any(|p| is_under(p, &dir, &canonical_dir));
        if !kept {
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_platform::FakeState;

    struct Setup {
        _dir: tempfile::TempDir,
        data: PathBuf,
        source: PathBuf,
        state: FakeState,
        platform: Platform,
    }

    fn setup() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let source = dir.path().join("pkg");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("alweice-hub"), b"cli binary").unwrap();
        fs::write(source.join("alweice-hubw"), b"background binary!").unwrap();
        let state = FakeState::new(dir.path().join("home")).with_data_dir(data.clone());
        let platform = Platform::fake(state.clone());
        Setup {
            _dir: dir,
            data,
            source,
            state,
            platform,
        }
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn copies_both_executables_once() {
        let s = setup();
        let target = ensure_runtime_copy_from(&s.platform, &s.data, &s.source).unwrap();
        assert_eq!(target, s.data.join("runtime").join("0.2.0"));
        assert_eq!(names(&target), ["alweice-hub", "alweice-hubw"]);
        for name in ["alweice-hub", "alweice-hubw"] {
            assert_eq!(
                fs::metadata(target.join(name)).unwrap().len(),
                fs::metadata(s.source.join(name)).unwrap().len()
            );
        }
        assert_eq!(names(&s.data.join("runtime")), ["0.2.0"]);

        fs::write(target.join("marker"), b"").unwrap();
        ensure_runtime_copy_from(&s.platform, &s.data, &s.source).unwrap();
        assert!(target.join("marker").exists());
    }

    #[test]
    fn same_name_is_copied_once() {
        let s = setup();
        s.state.set_exe_names("alweice-hub", "alweice-hub");
        let target = ensure_runtime_copy_from(&s.platform, &s.data, &s.source).unwrap();
        assert_eq!(names(&target), ["alweice-hub"]);
    }

    #[test]
    fn missing_source_fails_and_cleans_up() {
        let s = setup();
        fs::remove_file(s.source.join("alweice-hubw")).unwrap();
        assert!(ensure_runtime_copy_from(&s.platform, &s.data, &s.source).is_err());
        assert!(!s.data.join("runtime").join("0.2.0").exists());
        assert!(names(&s.data.join("runtime")).is_empty());
    }

    #[test]
    fn another_copy_in_progress_is_left_alone() {
        let s = setup();
        let other = s.data.join("runtime").join(".tmp-0.2.0-1");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("alweice-hub"), b"partial").unwrap();
        ensure_runtime_copy_from(&s.platform, &s.data, &s.source).unwrap();
        assert_eq!(fs::read(other.join("alweice-hub")).unwrap(), b"partial");
    }

    #[test]
    fn runtime_as_a_file_fails() {
        let s = setup();
        fs::create_dir_all(&s.data).unwrap();
        fs::write(s.data.join("runtime"), b"").unwrap();
        assert!(ensure_runtime_copy_from(&s.platform, &s.data, &s.source).is_err());
    }

    #[test]
    fn cleanup_keeps_what_is_in_use() {
        let s = setup();
        let root = s.data.join("runtime");
        for name in [
            "0.1.0",
            "0.1.5",
            "0.1.8",
            "0.2.0",
            ".tmp-0.1.9-1",
            ".tmp-0.2.0-2",
        ] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        fs::write(root.join("stray-file"), b"").unwrap();
        s.state.add_process(
            7,
            root.join("0.1.5").join("alweice-hubw"),
            SystemTime::now(),
        );
        let login_item = root.join("0.1.8").join("alweice-hubw");

        clean_runtime_at(
            &s.platform,
            &s.data,
            Some(&login_item),
            SystemTime::now(),
            TMP_MAX_AGE,
        );
        assert_eq!(
            names(&root),
            [
                ".tmp-0.1.9-1",
                ".tmp-0.2.0-2",
                "0.1.5",
                "0.1.8",
                "0.2.0",
                "stray-file"
            ]
        );

        clean_runtime_at(
            &s.platform,
            &s.data,
            Some(&login_item),
            SystemTime::now() + Duration::from_secs(2 * 60 * 60),
            TMP_MAX_AGE,
        );
        assert_eq!(names(&root), ["0.1.5", "0.1.8", "0.2.0", "stray-file"]);
    }

    #[test]
    fn cleanup_keeps_versions_when_the_process_list_is_unreadable() {
        let s = setup();
        let root = s.data.join("runtime");
        for name in ["0.1.0", "0.2.0", ".tmp-0.1.9-1"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        clean_runtime_at(
            &s.platform,
            &s.data,
            None,
            SystemTime::now() + Duration::from_secs(2 * 60 * 60),
            TMP_MAX_AGE,
        );
        assert_eq!(names(&root), ["0.1.0", "0.2.0"]);
    }

    #[test]
    fn cleanup_without_runtime_does_nothing() {
        let s = setup();
        clean_runtime(&s.platform, &s.data, None);
        assert!(!s.data.join("runtime").exists());
    }
}
