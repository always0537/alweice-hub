use std::fs;
use std::path::Path;

use crate::release::{ReleaseError, SIG_FILE, SUMS_FILE, SignatureError, verify_folder};
use crate::testing::scripts::sha256sums;
use crate::testing::signer::TestSigner;
use crate::version::Version;

const EXE: (&str, &[u8]) = ("alweice-hub-x", b"the executable");
const WEB: (&str, &[u8]) = ("alweice-web.tar.gz", b"the web app");

fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}

fn signed_by(signer: &TestSigner, dir: &Path, files: &[(&str, &[u8])]) {
    let sums = sha256sums(files);
    let sig = signer.sig_file(&version("0.0.2"), sums.as_bytes());
    fs::write(dir.join(SUMS_FILE), sums).unwrap();
    fs::write(dir.join(SIG_FILE), sig).unwrap();
}

fn checked_after(change: impl FnOnce(&Path), of: &str) -> Result<(), ReleaseError> {
    let signer = TestSigner::from_seed([1; 32]);
    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in [EXE, WEB] {
        fs::write(dir.path().join(name), bytes).unwrap();
    }
    signed_by(&signer, dir.path(), &[EXE, WEB]);
    change(dir.path());
    let required = [EXE.0, WEB.0];
    verify_folder(
        dir.path(),
        Some(signer.public_key()),
        &version(of),
        &required,
    )
}

#[test]
fn a_folder_is_checked_file_by_file() {
    checked_after(|_| {}, "0.0.2").unwrap();
    for (name, _) in [EXE, WEB] {
        let changed = checked_after(|dir| fs::write(dir.join(name), "x").unwrap(), "0.0.2");
        assert!(matches!(changed, Err(ReleaseError::Mismatch(of)) if of == name));
        let gone = checked_after(|dir| fs::remove_file(dir.join(name)).unwrap(), "0.0.2");
        assert!(matches!(gone, Err(ReleaseError::Io { path, .. }) if path.ends_with(name)));
    }
}

#[test]
fn a_file_that_was_not_released_is_refused() {
    let added = checked_after(
        |dir| fs::write(dir.join("version.dll"), "x").unwrap(),
        "0.0.2",
    );
    assert!(matches!(added, Err(ReleaseError::NotListed(of)) if of == "version.dll"));
    let folder = checked_after(|dir| fs::create_dir(dir.join("more")).unwrap(), "0.0.2");
    assert!(matches!(folder, Err(ReleaseError::NotListed(of)) if of == "more"));
}

#[test]
fn a_folder_signed_for_another_version_or_by_others_is_refused() {
    let refused = |result| {
        matches!(
            result,
            Err(ReleaseError::Signature(SignatureError::Mismatch))
        )
    };
    assert!(refused(checked_after(|_| {}, "0.0.3")));
    let by_others = |dir: &Path| signed_by(&TestSigner::from_seed([2; 32]), dir, &[EXE, WEB]);
    assert!(refused(checked_after(by_others, "0.0.2")));
}
