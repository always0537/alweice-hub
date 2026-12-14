//! What the update the web app starts relies on, as processes: `install --update` recording a
//! refusal in the result file.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::install_env::Env;
use common::{files_under, put_installed, text};
use serde_json::{Value, json};

/// The result file, as JSON.
fn result(file: &Path) -> Value {
    let text = fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

/// Every file under `bin/` with its bytes.
fn bin_snapshot(e: &Env) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files: Vec<_> = files_under(&e.bin())
        .into_iter()
        .map(|p| {
            let bytes = fs::read(&p).unwrap();
            (p, bytes)
        })
        .collect();
    files.sort();
    files
}

/// `0.0.1` installed (`bin/VERSION` too), nothing running.
fn installed_0_0_1(e: &Env) {
    put_installed(&e.data(), Some("0.0.1"));
    fs::write(e.bin().join("VERSION"), "0.0.1\n").unwrap();
}

/// An older version's `install --update` refuses before it changes anything, and says why in the
/// result file.
#[test]
fn an_install_that_refuses_records_why() {
    let e = Env::new();
    installed_0_0_1(&e);
    let before = bin_snapshot(&e);
    let file = e.data().join("update-result.json");
    let older = e.downloaded("0.0.0", false);
    let mut cmd = e.cmd(
        &older,
        &[
            "install",
            "--update",
            "--result-file",
            file.to_str().unwrap(),
        ],
    );
    cmd.env("HUB_TEST_NO_SYSTEMD", "1");
    let out = cmd.output().unwrap();
    assert_eq!(out.status.code(), Some(1), "stderr: {}", text(&out.stderr));
    let message = "Alweice Hub 0.0.1 is installed, which is newer than 0.0.0. To install an older \
                   version, run alweice-hub uninstall --purge first.";
    assert_eq!(text(&out.stderr).trim_end(), message);
    assert_eq!(
        result(&file),
        json!({
            "status": "failed",
            "step": null,
            "message": message,
            "log": null,
            "kept": null,
            "rollbackFailed": false,
        })
    );
    assert_eq!(bin_snapshot(&e), before);
}
