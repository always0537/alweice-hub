#![allow(dead_code)]

use std::path::Path;

use hub_client::testing::fake_release::FakeRelease;
use hub_client::testing::release;
use hub_client::testing::signer::TestSigner;

use super::sidecar;

pub const ARCHIVE: &str = release::ARCHIVE;

pub fn asset() -> &'static str {
    hub_platform::release_asset_name().expect("no release asset for this platform")
}

pub fn sidecar_asset(ending: &str) -> String {
    format!("{}.{ending}", asset())
}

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

pub fn point_at(exe: &Path, server: &FakeRelease, signer: &TestSigner) {
    std::fs::write(sidecar(exe, "test-latest-url"), server.latest_url()).unwrap();
    std::fs::write(sidecar(exe, "test-update-key"), signer.public_key_hex()).unwrap();
}
