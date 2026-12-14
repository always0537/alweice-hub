//! A signed release on a fake Release server, for the tests that run `update`: publish a version
//! the way the release workflow does (the executable under its Release name, its sidecars, the
//! web app archive, `SHA256SUMS`, `SHA256SUMS.sig`, `latest.json`), and point an installed test
//! build at it. Everything is `pub` so the next test file uses it as it is; to break one file,
//! `server.put` or `server.not_found` it after `publish` (later answers replace earlier ones).

#![allow(dead_code)]

use std::path::Path;

use hub_client::testing::fake_release::FakeRelease;
use hub_client::testing::release;
use hub_client::testing::signer::TestSigner;

use super::sidecar;

/// The web app archive on every Release.
pub const ARCHIVE: &str = release::ARCHIVE;

/// This machine's release asset name (`hub_platform::release_asset_name().unwrap()`).
pub fn asset() -> &'static str {
    hub_platform::release_asset_name().expect("no release asset for this platform")
}

/// `<asset>.<ending>`, e.g. `sidecar_asset("test-fail-serve")`.
pub fn sidecar_asset(ending: &str) -> String {
    format!("{}.{ending}", asset())
}

/// Publishes `version` on `server`, signed by `signer`, and makes it the latest
/// (`hub_client::testing::release::publish`), with this build
/// (`env!("CARGO_BIN_EXE_alweice-hub")`) as `<asset>`.
pub fn publish(
    server: &FakeRelease,
    signer: &TestSigner,
    version: &str,
    web: bool,
    extra: &[(&str, &[u8])],
) {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_alweice-hub")).unwrap();
    release::publish(server, signer, version, asset(), &exe, web, extra);
}

/// Points an installed test build at `server` and `signer`'s key: writes
/// `<exe>.test-latest-url` (= `server.latest_url()`) and `<exe>.test-update-key`
/// (= `signer.public_key_hex()`).
pub fn point_at(exe: &Path, server: &FakeRelease, signer: &TestSigner) {
    std::fs::write(sidecar(exe, "test-latest-url"), server.latest_url()).unwrap();
    std::fs::write(sidecar(exe, "test-update-key"), signer.public_key_hex()).unwrap();
}
