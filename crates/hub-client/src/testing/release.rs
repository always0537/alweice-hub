use crate::testing::fake_release::FakeRelease;
use crate::testing::scripts::sha256sums;
use crate::testing::signer::TestSigner;
use crate::version::Version;

pub const ARCHIVE: &str = "alweice-web.tar.gz";

pub const APP_DIV: &str = r#"<div id="app"></div>"#;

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
