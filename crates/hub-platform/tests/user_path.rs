#![cfg(unix)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use hub_platform::OsNames;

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
