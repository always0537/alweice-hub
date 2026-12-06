//! The record files in the data directory: `core.json` (written by the core `run` starts) and
//! `desktop.json` (written by the desktop app). A file that does not match its format counts as
//! missing.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

pub const CORE_FILE: &str = "core.json";
pub const DESKTOP_FILE: &str = "desktop.json";

pub fn core_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CORE_FILE)
}

pub fn desktop_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join(DESKTOP_FILE)
}

/// Writes `<name>.<pid>.tmp` next to `path`, then renames it over `path`, so a reader never sees
/// half a file. Creates the directory when it is missing.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no parent directory"))?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?;
    if !dir.as_os_str().is_empty() {
        fs::create_dir_all(dir)?;
    }
    let mut tmp_name = name.to_os_string();
    tmp_name.push(format!(".{}.tmp", std::process::id()));
    let tmp = path.with_file_name(tmp_name);
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// A JSON object of the expected shape; anything else (an array, a wrong type) is `None`.
fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = fs::read(path).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    if !value.is_object() {
        return None;
    }
    serde_json::from_value(value).ok()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoreFile {
    pub pid: u32,
    pub port: u16,
    /// When the OS created the core process (see `time::format_time`).
    pub started_at: String,
}

pub fn read_core_file(data_dir: &Path) -> Option<CoreFile> {
    read_json(&core_file_path(data_dir))
}

pub fn write_core_file(data_dir: &Path, record: &CoreFile) -> io::Result<()> {
    let bytes = serde_json::to_vec(record).map_err(io::Error::other)?;
    write_atomic(&core_file_path(data_dir), &bytes)
}

/// Removes `core.json` only when it records `pid`; returns whether it did.
pub fn remove_core_file_if(data_dir: &Path, pid: u32) -> bool {
    match read_core_file(data_dir) {
        Some(record) if record.pid == pid => fs::remove_file(core_file_path(data_dir)).is_ok(),
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopFile {
    /// The desktop app's executable. Only ever checked for existence, never run.
    pub app: String,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub window_open: bool,
}

pub fn read_desktop_file(data_dir: &Path) -> Option<DesktopFile> {
    read_json::<DesktopFile>(&desktop_file_path(data_dir)).filter(|d| !d.app.is_empty())
}

pub fn write_desktop_file(data_dir: &Path, record: &DesktopFile) -> io::Result<()> {
    let bytes = serde_json::to_vec(record).map_err(io::Error::other)?;
    write_atomic(&desktop_file_path(data_dir), &bytes)
}

pub fn remove_desktop_file(data_dir: &Path) -> io::Result<()> {
    fs::remove_file(desktop_file_path(data_dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn core(pid: u32) -> CoreFile {
        CoreFile {
            pid,
            port: 7801,
            started_at: "2026-12-20T08:00:00.000Z".to_string(),
        }
    }

    fn write_raw(dir: &Path, name: &str, text: &str) {
        fs::write(dir.join(name), text).unwrap();
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp"))
            .collect()
    }

    #[test]
    fn core_file_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        write_core_file(dir.path(), &core(4242)).unwrap();
        assert_eq!(read_core_file(dir.path()), Some(core(4242)));
        let text = fs::read_to_string(core_file_path(dir.path())).unwrap();
        assert!(text.contains("\"startedAt\""), "{text}");
    }

    #[test]
    fn core_file_rejects_bad_content() {
        let dir = tempfile::tempdir().unwrap();
        for text in [
            "{not json",
            r#"{"pid": 1, "port": 7801}"#,
            r#"{"pid": "12", "port": 7801, "startedAt": "x"}"#,
            r#"{"pid": 1, "port": 70000, "startedAt": "x"}"#,
            r#"[1, 7801, "x"]"#,
        ] {
            write_raw(dir.path(), CORE_FILE, text);
            assert_eq!(read_core_file(dir.path()), None, "{text}");
        }
        fs::remove_file(core_file_path(dir.path())).unwrap();
        assert_eq!(read_core_file(dir.path()), None);
    }

    #[test]
    fn core_file_removed_only_for_its_pid() {
        let dir = tempfile::tempdir().unwrap();
        write_core_file(dir.path(), &core(4242)).unwrap();
        assert!(!remove_core_file_if(dir.path(), 1));
        assert!(core_file_path(dir.path()).exists());
        assert!(remove_core_file_if(dir.path(), 4242));
        assert!(!core_file_path(dir.path()).exists());
    }

    #[test]
    fn desktop_file_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let record = DesktopFile {
            app: r"C:\Users\u\AppData\Local\Alweice Hub\Alweice Hub.exe".to_string(),
            pid: Some(5151),
            started_at: Some("2026-12-20T08:00:00.000Z".to_string()),
            port: Some(7800),
            window_open: true,
        };
        write_desktop_file(dir.path(), &record).unwrap();
        assert_eq!(read_desktop_file(dir.path()), Some(record));
        let text = fs::read_to_string(desktop_file_path(dir.path())).unwrap();
        assert!(text.contains("\"windowOpen\""), "{text}");
        remove_desktop_file(dir.path()).unwrap();
        assert_eq!(read_desktop_file(dir.path()), None);
    }

    #[test]
    fn desktop_file_optional_fields() {
        let dir = tempfile::tempdir().unwrap();
        write_raw(
            dir.path(),
            DESKTOP_FILE,
            r#"{"app": "x", "pid": null, "startedAt": null, "port": null}"#,
        );
        assert_eq!(
            read_desktop_file(dir.path()),
            Some(DesktopFile {
                app: "x".to_string(),
                pid: None,
                started_at: None,
                port: None,
                window_open: false,
            })
        );
        write_raw(dir.path(), DESKTOP_FILE, r#"{"app": "x"}"#);
        assert!(read_desktop_file(dir.path()).is_some());
    }

    #[test]
    fn desktop_file_rejects_bad_content() {
        let dir = tempfile::tempdir().unwrap();
        for text in [
            r#"{"pid": 1}"#,
            r#"{"app": ""}"#,
            r#"{"app": "x", "pid": "12"}"#,
            r#"{"app": 5}"#,
            r#"["x"]"#,
            "garbage",
        ] {
            write_raw(dir.path(), DESKTOP_FILE, text);
            assert_eq!(read_desktop_file(dir.path()), None, "{text}");
        }
    }

    #[test]
    fn write_atomic_overwrites_and_leaves_no_tmp() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("sub").join("f.json");
        write_atomic(&target, b"one").unwrap();
        write_atomic(&target, b"two").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"two");
        assert!(leftovers(&dir.path().join("sub")).is_empty());
    }
}
