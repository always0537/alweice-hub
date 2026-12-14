//! A signed release as the release workflow publishes it, on a [`FakeRelease`]: an executable
//! under its Release name, its sidecars, the web app archive, `SHA256SUMS`, `SHA256SUMS.sig`
//! and `latest.json`. For the tests that run `update`, here (`hub-cli`) or on a remote machine
//! (`hub-core`'s container tests). To break one file, `server.put` or `server.not_found` it
//! after [`publish`] (later answers replace earlier ones).

use crate::testing::fake_release::FakeRelease;
use crate::testing::scripts::sha256sums;
use crate::testing::signer::TestSigner;
use crate::version::Version;

/// The web app archive on every Release.
pub const ARCHIVE: &str = "alweice-web.tar.gz";

/// The body of the fake web app's `index.html` ([`web_tarball`]).
pub const APP_DIV: &str = r#"<div id="app"></div>"#;

/// A fake `alweice-web.tar.gz`: `index.html`, `assets/x.js` and `version.txt`.
pub fn web_tarball(version: &str) -> Vec<u8> {
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::default(),
    ));
    let files: [(&str, String); 3] = [
        (
            "index.html",
            format!("<!doctype html><title>Alweice Hub</title>{APP_DIV}"),
        ),
        ("assets/x.js", "console.log(1)".to_string()),
        ("version.txt", format!("{version}\n")),
    ];
    for (name, body) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, name, body.as_bytes())
            .unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

/// Publishes `version` on `server`, signed by `signer`, and makes it the latest: `asset` (the
/// executable's Release name) with the bytes `exe`, `<asset>.test-version` (= `version`),
/// `alweice-web.tar.gz` when `web` ([`web_tarball`]), every `(name, bytes)` in `extra`;
/// `SHA256SUMS` over all of them; `SHA256SUMS.sig` by `signer`; then `latest.json`.
pub fn publish(
    server: &FakeRelease,
    signer: &TestSigner,
    version: &str,
    asset: &str,
    exe: &[u8],
    web: bool,
    extra: &[(&str, &[u8])],
) {
    let mut files: Vec<(String, Vec<u8>)> = vec![
        (asset.to_string(), exe.to_vec()),
        (format!("{asset}.test-version"), version.as_bytes().to_vec()),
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
