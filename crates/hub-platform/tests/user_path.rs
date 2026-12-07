//! Linux: the user's PATH through `<data>/env` and the marked line, in a fake home folder (no
//! real start file is touched). Windows' registry value is in `real_os.rs`.

#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use hub_platform::OsNames;

const MARKER: &str = "# added by Alweice Hub";

struct Setup {
    _dir: tempfile::TempDir,
    names: OsNames,
    data: PathBuf,
    bin: PathBuf,
}

fn setup(files: &[&str]) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    for name in files {
        fs::write(home.join(name), "# the user's own\n").unwrap();
    }
    let data = dir.path().join("data dir");
    Setup {
        names: OsNames {
            path_value: "unused".to_string(),
            home,
        },
        bin: data.join("bin"),
        data,
        _dir: dir,
    }
}

fn marked(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|l| l.ends_with(MARKER))
        .map(str::to_string)
        .collect()
}

fn check(files: &[&str], expected: &[&str], absent: &[&str]) {
    let s = setup(files);
    let p = hub_platform::native();
    assert!(p.user_path_add(&s.bin, &s.data, &s.names).unwrap());
    assert!(!p.user_path_add(&s.bin, &s.data, &s.names).unwrap());
    assert!(p.user_path_contains(&s.bin, &s.data, &s.names));
    let line = format!(". \"{}/env\" {MARKER}", s.data.display());
    for name in expected {
        assert_eq!(
            marked(&s.names.home.join(name)),
            vec![line.clone()],
            "{name}"
        );
    }
    for name in absent {
        assert!(!s.names.home.join(name).exists(), "{name}");
    }
    p.user_path_remove(&s.bin, &s.data, &s.names).unwrap();
    for name in expected {
        assert_eq!(
            fs::read_to_string(s.names.home.join(name)).unwrap(),
            if files.contains(name) {
                "# the user's own\n"
            } else {
                ""
            },
            "{name}"
        );
    }
    assert!(!s.data.join("env").exists());
    assert!(!p.user_path_contains(&s.bin, &s.data, &s.names));
}

#[test]
fn only_profile() {
    check(
        &[".profile"],
        &[".profile", ".bashrc"],
        &[".bash_profile", ".bash_login", ".zshenv"],
    );
}

#[test]
fn with_bash_login() {
    check(
        &[".bash_login"],
        &[".profile", ".bashrc", ".bash_login"],
        &[".bash_profile", ".zshenv"],
    );
}

#[test]
fn with_bash_profile() {
    check(
        &[".bash_profile"],
        &[".profile", ".bashrc", ".bash_profile"],
        &[".bash_login", ".zshenv"],
    );
}

#[test]
fn with_zshenv() {
    check(
        &[".zshenv"],
        &[".profile", ".bashrc", ".zshenv"],
        &[".bash_profile", ".bash_login"],
    );
}

/// Sourcing `env` puts `bin` on PATH once, also when sourced twice.
#[test]
fn env_adds_bin_once() {
    let s = setup(&[]);
    let p = hub_platform::native();
    p.user_path_add(&s.bin, &s.data, &s.names).unwrap();
    let env = s.data.join("env");
    let out = Command::new("sh")
        .arg("-c")
        .arg(r#". "$1"; . "$1"; printf '%s' "$PATH""#)
        .arg("sh")
        .arg(&env)
        .env("PATH", "/usr/bin:/bin")
        .output()
        .unwrap();
    assert!(out.status.success());
    let path = String::from_utf8(out.stdout).unwrap();
    let bin = s.bin.display().to_string();
    assert_eq!(path, format!("{bin}:/usr/bin:/bin"));
    assert_eq!(path.split(':').filter(|e| *e == bin).count(), 1);
}
