//! `download_verified`: `SHA256SUMS` and its signature first, then every file checked against
//! `SHA256SUMS`; no other file is downloaded when the signature does not verify.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use hub_client::release::{
    ReleaseError, SIG_FILE, SUMS_FILE, SignatureError, TEST_RELEASE_BASE_ENV, download_verified,
    download_verified_from, executable_hashes, release_sums_from,
};
use hub_client::testing::fake_release::FakeRelease;
use hub_client::testing::signer::TestSigner;
use hub_client::version::Version;
use sha2::{Digest, Sha256};

const HELPER_ENV: &str = "HUB_TEST_HELPER";
const VERSION: &str = "0.4.0";

const FILES: &[(&str, &[u8])] = &[
    ("a.bin", b"first file"),
    ("b.bin", b"second file"),
    ("c.bin", b"optional file"),
];

fn v(s: &str) -> Version {
    Version::parse(s).unwrap()
}

fn key(seed: u8) -> Option<[u8; 32]> {
    Some(TestSigner::from_seed([seed; 32]).public_key())
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `SHA256SUMS` for `files`: `<hex>  <name>\n` lines, sorted by name.
fn sums_for(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut sorted = files.to_vec();
    sorted.sort_by_key(|(name, _)| *name);
    sorted
        .iter()
        .map(|(name, bytes)| format!("{}  {name}\n", sha256_hex(bytes)))
        .collect::<String>()
        .into_bytes()
}

/// A Release of `VERSION` with `files`, all listed in `SHA256SUMS`, signed by `signer`.
fn release(signer: &TestSigner, files: &[(&str, &[u8])]) -> FakeRelease {
    let server = FakeRelease::start();
    let sums = sums_for(files);
    server.put(VERSION, SUMS_FILE, &sums);
    server.put(
        VERSION,
        SIG_FILE,
        signer.sig_file(&v(VERSION), &sums).as_bytes(),
    );
    for (name, bytes) in files {
        server.put(VERSION, name, bytes);
    }
    server
}

/// The usual call: `a.bin` and `b.bin` required, `c.bin` optional.
fn run(server: &FakeRelease, key: Option<[u8; 32]>, dir: &Path) -> Result<(), ReleaseError> {
    download_verified_from(
        &server.base(),
        key,
        &v(VERSION),
        &["a.bin", "b.bin"],
        &["c.bin"],
        dir,
    )
}

fn paths(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| format!("/v{VERSION}/{n}")).collect()
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn gets_and_checks_every_file() {
    let signer = TestSigner::from_seed([1; 32]);
    let server = release(&signer, FILES);
    let dir = tempfile::tempdir().unwrap();
    run(&server, key(1), dir.path()).unwrap();
    assert_eq!(
        names_in(dir.path()),
        [SUMS_FILE, SIG_FILE, "a.bin", "b.bin", "c.bin"]
    );
    for (name, bytes) in FILES {
        assert_eq!(fs::read(dir.path().join(name)).unwrap(), *bytes, "{name}");
    }
    assert_eq!(
        fs::read(dir.path().join(SUMS_FILE)).unwrap(),
        sums_for(FILES)
    );
    assert_eq!(
        server.requests(),
        paths(&[SUMS_FILE, SIG_FILE, "a.bin", "b.bin", "c.bin"])
    );
}

#[test]
fn missing_signature_downloads_nothing_else() {
    let signer = TestSigner::from_seed([1; 32]);
    let server = release(&signer, FILES);
    server.not_found(VERSION, SIG_FILE);
    let dir = tempfile::tempdir().unwrap();
    let err = run(&server, key(1), dir.path()).unwrap_err();
    assert!(
        matches!(err, ReleaseError::Signature(SignatureError::Missing)),
        "{err:?}"
    );
    assert_eq!(server.requests(), paths(&[SUMS_FILE, SIG_FILE]));
}

#[test]
fn wrong_key_downloads_nothing_else() {
    let signer = TestSigner::from_seed([2; 32]);
    let server = release(&signer, FILES);
    let dir = tempfile::tempdir().unwrap();
    let err = run(&server, key(1), dir.path()).unwrap_err();
    assert!(
        matches!(err, ReleaseError::Signature(SignatureError::Mismatch)),
        "{err:?}"
    );
    assert_eq!(server.requests(), paths(&[SUMS_FILE, SIG_FILE]));
}

#[test]
fn no_key_is_a_mismatch() {
    let signer = TestSigner::from_seed([1; 32]);
    let server = release(&signer, FILES);
    let dir = tempfile::tempdir().unwrap();
    let err = run(&server, None, dir.path()).unwrap_err();
    assert!(
        matches!(err, ReleaseError::Signature(SignatureError::Mismatch)),
        "{err:?}"
    );
    assert_eq!(server.requests(), paths(&[SUMS_FILE, SIG_FILE]));
}

#[test]
fn malformed_signature_is_a_signature_error() {
    let signer = TestSigner::from_seed([1; 32]);
    for sig in [&b"@@@\n"[..], &[0xff, 0xfe][..]] {
        let server = release(&signer, FILES);
        server.put(VERSION, SIG_FILE, sig);
        let dir = tempfile::tempdir().unwrap();
        let err = run(&server, key(1), dir.path()).unwrap_err();
        assert!(
            matches!(err, ReleaseError::Signature(SignatureError::Malformed)),
            "{sig:?}: {err:?}"
        );
        assert_eq!(server.requests(), paths(&[SUMS_FILE, SIG_FILE]), "{sig:?}");
    }
}

#[test]
fn missing_sums_is_a_download_error() {
    let signer = TestSigner::from_seed([1; 32]);
    let server = release(&signer, FILES);
    server.not_found(VERSION, SUMS_FILE);
    let dir = tempfile::tempdir().unwrap();
    let err = run(&server, key(1), dir.path()).unwrap_err();
    assert!(
        matches!(err, ReleaseError::Status { status: 404, .. }),
        "{err:?}"
    );
    assert!(err.to_string().contains("/SHA256SUMS"), "{err}");
    assert_eq!(server.requests(), paths(&[SUMS_FILE]));
}

#[test]
fn missing_required_file_fails() {
    let signer = TestSigner::from_seed([1; 32]);
    let server = release(&signer, FILES);
    server.not_found(VERSION, "b.bin");
    let dir = tempfile::tempdir().unwrap();
    let err = run(&server, key(1), dir.path()).unwrap_err();
    assert!(
        matches!(err, ReleaseError::Status { status: 404, .. }),
        "{err:?}"
    );
    assert!(err.to_string().contains("b.bin"), "{err}");
}

#[test]
fn missing_optional_file_is_skipped() {
    let signer = TestSigner::from_seed([1; 32]);
    let server = release(&signer, FILES);
    server.not_found(VERSION, "c.bin");
    let dir = tempfile::tempdir().unwrap();
    run(&server, key(1), dir.path()).unwrap();
    assert!(!dir.path().join("c.bin").exists());
    assert!(!dir.path().join("c.bin.part").exists());
    assert_eq!(
        names_in(dir.path()),
        [SUMS_FILE, SIG_FILE, "a.bin", "b.bin"]
    );
}

#[test]
fn changed_file_is_a_mismatch() {
    let signer = TestSigner::from_seed([1; 32]);
    for name in ["a.bin", "c.bin"] {
        let server = release(&signer, FILES);
        server.put(VERSION, name, b"changed");
        let dir = tempfile::tempdir().unwrap();
        let err = run(&server, key(1), dir.path()).unwrap_err();
        assert!(
            matches!(&err, ReleaseError::Mismatch(n) if n == name),
            "{name}: {err:?}"
        );
        assert!(!dir.path().join(name).exists(), "{name}");
    }
}

#[test]
fn unlisted_file_fails() {
    let signer = TestSigner::from_seed([1; 32]);
    for name in ["a.bin", "c.bin"] {
        let listed: Vec<(&str, &[u8])> =
            FILES.iter().copied().filter(|(n, _)| *n != name).collect();
        let server = release(&signer, &listed);
        server.put(VERSION, name, b"not listed");
        let dir = tempfile::tempdir().unwrap();
        let err = run(&server, key(1), dir.path()).unwrap_err();
        assert!(
            matches!(&err, ReleaseError::NotListed(n) if n == name),
            "{name}: {err:?}"
        );
        assert!(!dir.path().join(name).exists(), "{name}");
    }
}

#[test]
fn signature_error_message_is_the_inner_one() {
    for e in [
        SignatureError::Malformed,
        SignatureError::Mismatch,
        SignatureError::Missing,
    ] {
        assert_eq!(ReleaseError::Signature(e).to_string(), e.to_string());
    }
}

/// `<this test executable>.test-update-key`, removed when dropped (also on a panic).
struct SidecarGuard(PathBuf);

impl SidecarGuard {
    fn write(text: &str) -> SidecarGuard {
        let mut name = std::env::current_exe().unwrap().into_os_string();
        name.push(".test-update-key");
        let guard = SidecarGuard(PathBuf::from(name));
        fs::write(&guard.0, text).unwrap();
        guard
    }
}

impl Drop for SidecarGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Run by `download_verified_uses_the_build_switches` in a child process: `download_verified`
/// with the base and key of this test build. Does nothing in a normal test run.
#[test]
fn helper_download_verified() {
    let Ok(dir) = std::env::var(HELPER_ENV) else {
        return;
    };
    download_verified(&v(VERSION), &["a.bin"], &[], Path::new(&dir)).unwrap();
    println!("verified");
}

/// The only test here that writes a sidecar, and the only one using `download_verified` (in a
/// child process, which has `HUB_TEST_RELEASE_BASE` set).
#[test]
fn download_verified_uses_the_build_switches() {
    let signer = TestSigner::from_seed([1; 32]);
    let server = release(&signer, &FILES[..1]);
    let _sidecar = SidecarGuard::write(&signer.public_key_hex());
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["helper_download_verified", "--exact", "--nocapture"])
        .env(HELPER_ENV, dir.path())
        .env(TEST_RELEASE_BASE_ENV, server.base())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout
            .lines()
            .any(|line| line.trim_end().ends_with("verified")),
        "{stdout}"
    );
    assert_eq!(fs::read(dir.path().join("a.bin")).unwrap(), FILES[0].1);
}

#[test]
fn a_releases_sums_are_downloaded_once_and_their_signature_checked_every_time() {
    let signer = TestSigner::from_seed([1; 32]);
    let files: &[(&str, &[u8])] = &[("alweice-hub-x", b"exe"), ("alweice-web.tar.gz", b"web")];
    let server = release(&signer, files);
    let cache = tempfile::tempdir().unwrap();
    let ask = |key| release_sums_from(&server.base(), key, &v(VERSION), cache.path());

    let sums = ask(key(1)).unwrap();
    assert_eq!(executable_hashes(&sums), [sha256_hex(b"exe")]);
    assert_eq!(ask(key(1)).unwrap(), sums);
    let once = paths(&[SUMS_FILE, SIG_FILE]);
    assert_eq!(server.requests(), once);

    // A copy that was changed is not believed.
    let copy = cache.path().join(VERSION).join(SUMS_FILE);
    fs::write(&copy, sums_for(&[("alweice-hub-x", b"evil")])).unwrap();
    assert_eq!(ask(key(1)).unwrap(), sums);
    assert_eq!(server.requests(), [once.clone(), once].concat());

    assert!(matches!(
        ask(key(2)).unwrap_err(),
        ReleaseError::Signature(SignatureError::Mismatch)
    ));
}
