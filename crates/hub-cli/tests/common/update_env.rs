//! A signed release on a fake Release server, for the tests that run `update`: publish a version
//! the way the release workflow does (the executable under its Release name, its sidecars, the
//! web app archive, `SHA256SUMS`, `SHA256SUMS.sig`, `latest.json`), and point an installed test
//! build at it. Everything is `pub` so the next test file uses it as it is; to break one file,
//! `server.put` or `server.not_found` it after `publish` (later answers replace earlier ones).

#![allow(dead_code)]

use std::path::Path;

use hub_client::testing::fake_release::FakeRelease;
use hub_client::testing::signer::TestSigner;
use hub_client::version::Version;

use super::{sha256sums, sidecar, web_tarball};

/// The web app archive on every Release.
pub const ARCHIVE: &str = "alweice-web.tar.gz";

/// This machine's release asset name (`hub_platform::release_asset_name().unwrap()`).
pub fn asset() -> &'static str {
    hub_platform::release_asset_name().expect("no release asset for this platform")
}

/// `<asset>.<ending>`, e.g. `sidecar_asset("test-fail-serve")`.
pub fn sidecar_asset(ending: &str) -> String {
    format!("{}.{ending}", asset())
}

/// Publishes `version` on `server`, signed by `signer`, and makes it the latest:
/// `<asset>` (this build's bytes, `env!("CARGO_BIN_EXE_alweice-hub")`),
/// `<asset>.test-version` (= `version`), `alweice-web.tar.gz` when `web`
/// (`super::web_tarball(version)`), every `(name, bytes)` in `extra`;
/// `SHA256SUMS` over all of them (`super::sha256sums`);
/// `SHA256SUMS.sig` = `signer.sig_file(&Version::parse(version).unwrap(), sums)`;
/// then `server.put_latest(version)`.
pub fn publish(
    server: &FakeRelease,
    signer: &TestSigner,
    version: &str,
    web: bool,
    extra: &[(&str, &[u8])],
) {
    let mut files: Vec<(String, Vec<u8>)> = vec![
        (
            asset().to_string(),
            std::fs::read(env!("CARGO_BIN_EXE_alweice-hub")).unwrap(),
        ),
        (sidecar_asset("test-version"), version.as_bytes().to_vec()),
    ];
    if web {
        files.push((ARCHIVE.to_string(), web_tarball(version)));
    }
    files.extend(
        extra
            .iter()
            .map(|(name, bytes)| (name.to_string(), bytes.to_vec())),
    );
    for (name, bytes) in &files {
        server.put(version, name, bytes);
    }
    let listed: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let sums = sha256sums(&listed);
    server.put(version, "SHA256SUMS", sums.as_bytes());
    let sig = signer.sig_file(&Version::parse(version).unwrap(), sums.as_bytes());
    server.put(version, "SHA256SUMS.sig", sig.as_bytes());
    server.put_latest(version);
}

/// Points an installed test build at `server` and `signer`'s key: writes
/// `<exe>.test-latest-url` (= `server.latest_url()`) and `<exe>.test-update-key`
/// (= `signer.public_key_hex()`).
pub fn point_at(exe: &Path, server: &FakeRelease, signer: &TestSigner) {
    std::fs::write(sidecar(exe, "test-latest-url"), server.latest_url()).unwrap();
    std::fs::write(sidecar(exe, "test-update-key"), signer.public_key_hex()).unwrap();
}
