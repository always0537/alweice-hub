#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use common::update_env;
use common::{DataDir, files_under, hub_at, put_installed, text};
use hub_client::testing::fake_release::FakeRelease;
use hub_client::testing::signer::TestSigner;

const NEW: &str = "0.0.2";
const KEY_HINT: &str = "If the signing key was changed recently, run the install command again.";

struct Setup {
    data: DataDir,
    installed: PathBuf,
    server: FakeRelease,
    signer: TestSigner,
}

impl Setup {
    fn new() -> Setup {
        let data = DataDir::new();
        let d = data.path();
        let installed = put_installed(&d, Some("0.0.1"));
        fs::write(d.join("bin").join("VERSION"), "0.0.1\n").unwrap();
        fs::write(d.join("hub.db"), b"not really a database").unwrap();
        let signer = TestSigner::from_seed([1; 32]);
        let server = FakeRelease::start();
        update_env::point_at(&installed, &server, &signer);
        Setup {
            data,
            installed,
            server,
            signer,
        }
    }

    fn published() -> Setup {
        let s = Setup::new();
        update_env::publish(&s.server, &s.signer, NEW, false, &[]);
        s
    }

    fn d(&self) -> PathBuf {
        self.data.path()
    }

    fn update_dir(&self) -> PathBuf {
        self.d().join("update")
    }

    fn log(&self) -> PathBuf {
        self.d().join("logs").join("core.log")
    }

    fn update_as(&self, exe: &Path, args: &[&str]) -> Output {
        hub_at(exe, &self.d(), args)
            .env("HUB_TEST_RELEASE_BASE", self.server.base())
            .output()
            .unwrap()
    }

    fn update(&self) -> Output {
        self.update_as(&self.installed, &["update"])
    }

    fn snapshot(&self) -> Snapshot {
        snapshot(&self.d())
    }
}

type Prepare<'a> = &'a dyn Fn(&Setup);

type Snapshot = (Vec<(PathBuf, Vec<u8>)>, Vec<u8>);

fn snapshot(data: &Path) -> Snapshot {
    let mut files: Vec<(PathBuf, Vec<u8>)> = files_under(&data.join("bin"))
        .into_iter()
        .map(|p| {
            let bytes = fs::read(&p).unwrap();
            (p, bytes)
        })
        .collect();
    files.sort();
    (files, fs::read(data.join("hub.db")).unwrap())
}

fn stderr_line(out: &Output) -> String {
    text(&out.stderr).trim_end_matches(['\r', '\n']).to_string()
}

fn assert_failed_untouched(s: &Setup, out: &Output, before: &Snapshot) {
    assert_eq!(out.status.code(), Some(1), "stderr: {}", text(&out.stderr));
    assert!(!s.update_dir().exists());
    assert_eq!(&s.snapshot(), before);
}

fn assert_step_failure(s: &Setup, out: &Output, step: &str) {
    let err = stderr_line(out);
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(
        err.starts_with(&format!("Update failed at {step}: ")),
        "{err}"
    );
    assert!(
        err.ends_with(&format!(". Log: {}", s.log().display())),
        "{err}"
    );
}

#[test]
fn update_is_refused_while_the_lock_is_held() {
    let s = Setup::published();
    let before = s.snapshot();
    let _lock = hub_client::install_lock::acquire(&s.d()).unwrap();
    let out = s.update();
    assert_eq!(
        stderr_line(&out),
        "Another install or uninstall is running. Try again when it finishes."
    );
    assert_failed_untouched(&s, &out, &before);
    assert!(s.server.requests().is_empty());
}

#[test]
fn update_checksum_mismatch_fails_at_verify() {
    let s = Setup::published();
    s.server.put(NEW, update_env::asset(), b"other");
    let before = s.snapshot();
    let out = s.update();
    assert_step_failure(&s, &out, "verify");
    assert_failed_untouched(&s, &out, &before);
}

#[test]
fn update_signature_problems_fail_with_the_key_hint() {
    let other_key = |s: &Setup| {
        update_env::publish(&s.server, &TestSigner::from_seed([2; 32]), NEW, false, &[]);
    };
    let no_sig = |s: &Setup| {
        update_env::publish(&s.server, &s.signer, NEW, false, &[]);
        s.server.not_found(NEW, "SHA256SUMS.sig");
    };
    let bad_sig = |s: &Setup| {
        update_env::publish(&s.server, &s.signer, NEW, false, &[]);
        s.server.put(NEW, "SHA256SUMS.sig", b"not base64\n");
    };
    let cases: [(Prepare, &str); 3] = [
        (
            &other_key,
            "The signature in SHA256SUMS.sig does not match SHA256SUMS",
        ),
        (&no_sig, "The release has no SHA256SUMS.sig"),
        (&bad_sig, "SHA256SUMS.sig is not a valid signature"),
    ];
    for (prepare, message) in cases {
        let s = Setup::new();
        prepare(&s);
        let before = s.snapshot();
        let out = s.update();
        let err = stderr_line(&out);
        let lines: Vec<&str> = err.lines().collect();
        assert_eq!(lines.len(), 2, "{err}");
        assert!(lines[0].starts_with("Update failed at verify: "), "{err}");
        assert!(lines[0].contains(message), "{err}");
        assert!(
            lines[0].ends_with(&format!(". Log: {}", s.log().display())),
            "{err}"
        );
        assert_eq!(lines[1], KEY_HINT);
        assert_failed_untouched(&s, &out, &before);
        let asset_path = format!("/v{NEW}/{}", update_env::asset());
        assert!(
            !s.server.requests().contains(&asset_path),
            "{:?}",
            s.server.requests()
        );
    }
}
