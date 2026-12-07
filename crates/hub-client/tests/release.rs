//! `release`: `SHA256SUMS`, checking a file, unpacking the web app archive, downloading from the
//! fake Release server, and the download base.

use std::fs;
use std::io::Write;
use std::path::Path;

use flate2::Compression;
use flate2::write::GzEncoder;
use hub_client::release::{
    self, PRODUCTION_RELEASE_BASE, ReleaseError, base_url_from, download_from, extract_web,
    parse_sha256sums, proxy_for, sha256_file, verify,
};
use hub_client::testing::fake_release::FakeRelease;
use tar::{EntryType, Header};

const HASH_A: &str = "ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb"; // "a"
const HASH_B: &str = "3e23e8160039594a33894f6564e1b1348bbd7a0088d42c4acb73eeaed59c009d"; // "b"

// ---- SHA256SUMS ----

#[test]
fn sums_accepts_the_sha256sum_format() {
    let text = format!("{HASH_A}  alweice-web.tar.gz\n\n{HASH_B}  install.sh\n");
    let sums = parse_sha256sums(&text).unwrap();
    assert_eq!(sums.len(), 2);
    assert_eq!(sums["alweice-web.tar.gz"], HASH_A);
    assert_eq!(sums["install.sh"], HASH_B);
}

#[test]
fn sums_accepts_a_name_with_spaces_inside() {
    let sums = parse_sha256sums(&format!("{HASH_A}  a b")).unwrap();
    assert_eq!(sums["a b"], HASH_A);
}

#[test]
fn sums_rejects_malformed_lines() {
    let upper = HASH_A.to_uppercase();
    let short = &HASH_A[..63];
    let long = format!("{HASH_A}0");
    let bad = [
        format!("{HASH_A}   three-spaces"),
        format!("{HASH_A} one-space"),
        format!("{HASH_A} *binary-marker"),
        format!("{HASH_A}  *binary-marker"),
        format!("{HASH_A}  "),
        HASH_A.to_string(),
        format!("{upper}  upper-hex"),
        format!("{short}  short-hash"),
        format!("{long}  long-hash"),
        format!("{HASH_A}  crlf\r\n"),
        format!("{}  not-hex", "g".repeat(64)),
    ];
    for text in bad {
        let err = parse_sha256sums(&text).unwrap_err();
        assert!(matches!(err, ReleaseError::Sums(_)), "{text:?}: {err:?}");
    }
}

#[test]
fn sums_rejects_a_name_listed_twice() {
    let err = parse_sha256sums(&format!("{HASH_A}  x\n{HASH_B}  x\n")).unwrap_err();
    assert!(err.to_string().contains("x is listed twice"), "{err}");
}

// ---- verify ----

#[test]
fn verify_accepts_a_matching_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.bin");
    fs::write(&file, b"a").unwrap();
    let sums = parse_sha256sums(&format!("{HASH_A}  a.bin\n")).unwrap();
    verify(&file, "a.bin", &sums).unwrap();
    assert_eq!(sha256_file(&file).unwrap(), HASH_A);
}

#[test]
fn verify_rejects_and_deletes_a_mismatching_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.bin");
    fs::write(&file, b"b").unwrap();
    let sums = parse_sha256sums(&format!("{HASH_A}  a.bin\n")).unwrap();
    let err = verify(&file, "a.bin", &sums).unwrap_err();
    assert!(matches!(err, ReleaseError::Mismatch(_)), "{err:?}");
    assert_eq!(err.to_string(), "Checksum mismatch: a.bin");
    assert!(!file.exists(), "a file that does not match must not stay");
}

#[test]
fn verify_rejects_a_file_not_listed() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("c.bin");
    fs::write(&file, b"a").unwrap();
    let sums = parse_sha256sums(&format!("{HASH_A}  a.bin\n")).unwrap();
    let err = verify(&file, "c.bin", &sums).unwrap_err();
    assert!(matches!(err, ReleaseError::NotListed(_)), "{err:?}");
    assert!(
        err.to_string()
            .contains("c.bin is not listed in SHA256SUMS")
    );
    assert!(!file.exists(), "an unlisted file must not stay");
}

// ---- extract_web ----

/// How an archive entry is written.
enum Raw<'a> {
    File(&'a str, &'a [u8]),
    Dir(&'a str),
    Link(&'a str, EntryType, &'a str),
}

/// Writes the name straight into the header: `Header::set_path` refuses the bad paths the tests
/// need.
fn header(name: &str, kind: EntryType, size: u64) -> Header {
    let mut header = Header::new_old();
    let field = &mut header.as_old_mut().name;
    field.fill(0);
    field[..name.len()].copy_from_slice(name.as_bytes());
    header.set_entry_type(kind);
    header.set_size(size);
    header.set_mode(0o644);
    header
}

fn tar_gz(path: &Path, entries: &[Raw]) {
    let gz = GzEncoder::new(fs::File::create(path).unwrap(), Compression::default());
    let mut builder = tar::Builder::new(gz);
    for entry in entries {
        match entry {
            Raw::File(name, bytes) => {
                let mut h = header(name, EntryType::Regular, bytes.len() as u64);
                h.set_cksum();
                builder.append(&h, *bytes).unwrap();
            }
            Raw::Dir(name) => {
                let mut h = header(name, EntryType::Directory, 0);
                h.set_cksum();
                builder.append(&h, &[][..]).unwrap();
            }
            Raw::Link(name, kind, target) => {
                let mut h = header(name, *kind, 0);
                h.set_link_name(target).unwrap();
                h.set_cksum();
                builder.append(&h, &[][..]).unwrap();
            }
        }
    }
    builder
        .into_inner()
        .unwrap()
        .finish()
        .unwrap()
        .flush()
        .unwrap();
}

fn all_files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        out.push(path.display().to_string());
        if path.is_dir() {
            out.extend(all_files(&path));
        }
    }
    out
}

#[test]
fn extract_unpacks_files_and_folders() {
    let src = tempfile::tempdir().unwrap();
    let archive = src.path().join("alweice-web.tar.gz");
    tar_gz(
        &archive,
        &[
            Raw::File("index.html", b"<html>"),
            Raw::File("version.txt", b"0.3.0\n"),
            Raw::Dir("assets/"),
            Raw::File("assets/app.js", b"js"),
            Raw::File("./deep/er/x.css", b"css"),
        ],
    );
    let out = tempfile::tempdir().unwrap();
    let to = out.path().join("web");
    extract_web(&archive, &to).unwrap();
    assert_eq!(fs::read(to.join("index.html")).unwrap(), b"<html>");
    assert_eq!(fs::read(to.join("version.txt")).unwrap(), b"0.3.0\n");
    assert_eq!(fs::read(to.join("assets").join("app.js")).unwrap(), b"js");
    assert_eq!(
        fs::read(to.join("deep").join("er").join("x.css")).unwrap(),
        b"css"
    );
}

#[test]
fn extract_refuses_a_folder_that_is_not_empty() {
    let src = tempfile::tempdir().unwrap();
    let archive = src.path().join("w.tar.gz");
    tar_gz(&archive, &[Raw::File("index.html", b"x")]);
    let out = tempfile::tempdir().unwrap();
    fs::write(out.path().join("old"), b"old").unwrap();
    assert!(extract_web(&archive, out.path()).is_err());
    assert!(!out.path().join("index.html").exists());
}

/// Each bad archive fails, and nothing at all is written: not in the target folder, not next to
/// it.
#[test]
fn extract_rejects_unsafe_entries_and_writes_nothing() {
    let marker = format!("alweice-hub-test-abs-{}", std::process::id());
    let absolute = format!("/{marker}");
    let cases: Vec<(&str, Vec<Raw>)> = vec![
        (
            "dot-dot",
            vec![Raw::File("ok.txt", b"ok"), Raw::File("../x", b"evil")],
        ),
        ("dot-dot-inside", vec![Raw::File("a/../../x", b"evil")]),
        (
            "absolute",
            vec![Raw::File("ok.txt", b"ok"), Raw::File(&absolute, b"evil")],
        ),
        ("drive", vec![Raw::File("C:/x", b"evil")]),
        ("backslash", vec![Raw::File("..\\x", b"evil")]),
        (
            "symlink",
            vec![
                Raw::File("ok.txt", b"ok"),
                Raw::Link("link", EntryType::Symlink, "../x"),
            ],
        ),
        (
            "hardlink",
            vec![
                Raw::File("ok.txt", b"ok"),
                Raw::Link("link", EntryType::Link, "ok.txt"),
            ],
        ),
    ];
    for (what, entries) in cases {
        let src = tempfile::tempdir().unwrap();
        let archive = src.path().join("w.tar.gz");
        tar_gz(&archive, &entries);
        let out = tempfile::tempdir().unwrap();
        let to = out.path().join("web");
        let err = extract_web(&archive, &to).unwrap_err();
        assert!(matches!(err, ReleaseError::Archive(_)), "{what}: {err:?}");
        assert_eq!(all_files(out.path()), Vec::<String>::new(), "{what}");
        assert_eq!(all_files(src.path()).len(), 1, "{what}: only the archive");
    }
    assert!(!Path::new(&absolute).exists());
}

// ---- download ----

#[test]
fn download_from_the_fake_release() {
    let server = FakeRelease::start();
    let body: Vec<u8> = (0..200_000u32).flat_map(|n| n.to_le_bytes()).collect();
    server.put("0.3.0", "alweice-web.tar.gz", &body);
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("web.tar.gz");
    download_from(&server.base(), "0.3.0", "alweice-web.tar.gz", &to).unwrap();
    assert_eq!(fs::read(&to).unwrap(), body);
    assert_eq!(server.requests(), ["/v0.3.0/alweice-web.tar.gz"]);
    assert_eq!(
        fs::read_dir(dir.path()).unwrap().count(),
        1,
        "no .part left"
    );
}

#[test]
fn download_reports_a_404() {
    let server = FakeRelease::start();
    server.not_found("0.3.0", "SHA256SUMS");
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("SHA256SUMS");
    let err = download_from(&server.base(), "0.3.0", "SHA256SUMS", &to).unwrap_err();
    assert!(
        matches!(err, ReleaseError::Status { status: 404, .. }),
        "{err:?}"
    );
    let message = err.to_string();
    assert!(message.starts_with("Download failed: "), "{message}");
    assert!(message.contains("/v0.3.0/SHA256SUMS"), "{message}");
    assert!(message.contains("404"), "{message}");
    assert_eq!(
        fs::read_dir(dir.path()).unwrap().count(),
        0,
        "nothing written"
    );
}

#[test]
fn downloaded_wrong_content_fails_the_check() {
    let server = FakeRelease::start();
    server.put(
        "0.3.0",
        "SHA256SUMS",
        format!("{HASH_A}  a.bin\n").as_bytes(),
    );
    server.put("0.3.0", "a.bin", b"not a");
    let dir = tempfile::tempdir().unwrap();
    let sums_file = dir.path().join("SHA256SUMS");
    let file = dir.path().join("a.bin");
    download_from(&server.base(), "0.3.0", "SHA256SUMS", &sums_file).unwrap();
    download_from(&server.base(), "0.3.0", "a.bin", &file).unwrap();
    let sums = parse_sha256sums(&fs::read_to_string(&sums_file).unwrap()).unwrap();
    let err = verify(&file, "a.bin", &sums).unwrap_err();
    assert!(matches!(err, ReleaseError::Mismatch(_)), "{err:?}");
}

#[test]
fn download_reports_a_server_that_is_gone() {
    let base = {
        let server = FakeRelease::start();
        server.base()
    };
    let dir = tempfile::tempdir().unwrap();
    let err = download_from(&base, "0.3.0", "x", &dir.path().join("x")).unwrap_err();
    assert!(matches!(err, ReleaseError::Network { .. }), "{err:?}");
}

// ---- the base ----

#[test]
fn production_base_is_the_github_releases() {
    assert_eq!(
        PRODUCTION_RELEASE_BASE,
        "https://github.com/always0537/alweice-hub/releases/download"
    );
}

#[test]
fn base_is_production_unless_the_test_variable_is_set() {
    assert_eq!(base_url_from(None).unwrap(), PRODUCTION_RELEASE_BASE);
    assert_eq!(
        base_url_from(Some("http://127.0.0.1:9/")).unwrap(),
        "http://127.0.0.1:9"
    );
    assert_eq!(
        base_url_from(Some("https://example.test/r")).unwrap(),
        "https://example.test/r"
    );
    for empty in ["", "  "] {
        assert_eq!(base_url_from(Some(empty)).unwrap(), PRODUCTION_RELEASE_BASE);
    }
    for bad in ["ftp://x", "127.0.0.1:9", "http://"] {
        assert!(
            matches!(base_url_from(Some(bad)), Err(ReleaseError::BadBase(_))),
            "{bad:?}"
        );
    }
    assert_eq!(release::TEST_RELEASE_BASE_ENV, "HUB_TEST_RELEASE_BASE");
}

/// An `https://` base goes through rustls with the ring provider: the fake server does not speak
/// TLS, so the handshake fails with an error (a missing crypto provider would panic instead).
#[test]
fn https_goes_through_tls() {
    let server = FakeRelease::start();
    let base = server.base().replace("http://", "https://");
    let dir = tempfile::tempdir().unwrap();
    let err = download_from(&base, "0.3.0", "x", &dir.path().join("x")).unwrap_err();
    assert!(matches!(err, ReleaseError::Network { .. }), "{err:?}");
}

#[test]
fn download_from_an_empty_base_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let err = download_from("", "0.3.0", "x", &dir.path().join("x")).unwrap_err();
    assert!(matches!(err, ReleaseError::BadBase(_)), "{err:?}");
}

/// A write that fails halfway (here a file where a folder must go) leaves nothing behind, so a
/// retry is not refused for a folder that is not empty.
#[test]
fn extract_failing_while_writing_removes_what_it_wrote() {
    let src = tempfile::tempdir().unwrap();
    let archive = src.path().join("w.tar.gz");
    tar_gz(
        &archive,
        &[
            Raw::File("index.html", b"x"),
            Raw::File("a", b"file"),
            Raw::File("a/b", b"y"),
        ],
    );
    let out = tempfile::tempdir().unwrap();
    let missing = out.path().join("a").join("b").join("web");
    let err = extract_web(&archive, &missing).unwrap_err();
    assert!(matches!(err, ReleaseError::Io { .. }), "{err:?}");
    assert!(
        !out.path().join("a").exists(),
        "the parents it created go too"
    );

    let empty = out.path().join("empty");
    fs::create_dir(&empty).unwrap();
    extract_web(&archive, &empty).unwrap_err();
    assert!(empty.is_dir());
    assert_eq!(all_files(&empty), Vec::<String>::new());
}

#[test]
fn proxy_is_https_proxy_except_loopback_and_no_proxy() {
    let p = Some("http://proxy:3128");
    assert_eq!(proxy_for("github.com", p, None).as_deref(), p);
    assert_eq!(proxy_for("github.com", None, None), None);
    assert_eq!(proxy_for("github.com", Some(" "), None), None);
    for host in ["127.0.0.1", "localhost", "::1"] {
        assert_eq!(proxy_for(host, p, None), None, "{host}");
    }
    assert_eq!(proxy_for("github.com", p, Some("*")), None);
    assert_eq!(
        proxy_for("github.com", p, Some("example.com, github.com")),
        None
    );
    assert_eq!(
        proxy_for(
            "objects.githubusercontent.com",
            p,
            Some(".githubusercontent.com")
        ),
        None
    );
    assert_eq!(
        proxy_for(
            "objects.githubusercontent.com",
            p,
            Some("githubusercontent.com")
        ),
        None
    );
    assert_eq!(
        proxy_for("notgithub.com", p, Some("github.com")).as_deref(),
        p
    );
}
