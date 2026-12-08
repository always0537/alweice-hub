//! Files from a GitHub Release: download, check against the Release's `SHA256SUMS`, and unpack
//! the web app archive; the version of the latest release (`latest.json` on GitHub Pages); and
//! the release signature: `SHA256SUMS.sig` signs the version together with `SHA256SUMS`, and
//! `download_verified` checks it before it downloads any other file.
//!
//! A release build reads `latest.json` only from its built-in address, downloads only from its
//! built-in base, and accepts only its built-in public key; only a test build can point
//! elsewhere. `alweice-hub update` downloads through `download_verified`, so it checks the
//! signature and the SHA-256 of every file. `install` and `web install` check `SHA256SUMS`
//! only: a Release replaced as a whole is not caught there, only a partial or damaged download
//! is. There is no way to install a chosen version.

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use ed25519_dalek::{Signature, VerifyingKey};
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use tar::{Archive, EntryType};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::version::Version;

/// Where releases are downloaded from: `<base>/v<version>/<file>`. Fixed at build time; only a
/// test build can point somewhere else.
pub const PRODUCTION_RELEASE_BASE: &str =
    "https://github.com/always0537/alweice-hub/releases/download";

/// The checksum file on every Release.
pub const SUMS_FILE: &str = "SHA256SUMS";

/// The signature of `SHA256SUMS` (see `signing_message`).
pub const SIG_FILE: &str = "SHA256SUMS.sig";

/// A test build reads the base from this variable when it is set.
#[cfg(feature = "test-hooks")]
pub const TEST_RELEASE_BASE_ENV: &str = "HUB_TEST_RELEASE_BASE";

/// Where the version of the latest release is read from: `{"version":"<x.y.z>"}` on GitHub Pages.
/// Fixed at build time; only a test build can point somewhere else (see `latest_url`).
pub const PRODUCTION_LATEST_URL: &str = "https://always0537.github.io/alweice-hub/latest.json";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(300);

/// How long `latest_version_from` waits: to connect, and for the whole request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatestTimeouts {
    pub connect: Duration,
    pub total: Duration,
}

/// The timeouts `latest_version` uses.
pub const LATEST_TIMEOUTS: LatestTimeouts = LatestTimeouts {
    connect: Duration::from_secs(10),
    total: Duration::from_secs(20),
};

#[derive(Debug)]
pub enum ReleaseError {
    /// A download base that is not an `http(s)://` URL.
    BadBase(String),
    /// The server answered with a status other than 2xx.
    Status {
        url: String,
        status: u16,
    },
    /// No answer, a broken connection, or a refused redirect.
    Network {
        url: String,
        message: String,
    },
    Io {
        path: PathBuf,
        error: io::Error,
    },
    /// A `SHA256SUMS` line that is not `<64 lowercase hex>  <name>`, or a name listed twice.
    Sums(String),
    /// The file is not listed in `SHA256SUMS`.
    NotListed(String),
    /// The file's SHA-256 differs from `SHA256SUMS`.
    Mismatch(String),
    /// An archive entry that would write outside the folder, or is not a file or a folder.
    Archive(String),
    /// A `latest.json` that is not `{"version":"<major>.<minor>.<patch>"}`; `what` says why.
    BadLatest {
        url: String,
        what: String,
    },
    /// A test build without `<executable>.test-latest-url`: there is no `latest.json` to read.
    NoLatestUrl,
    /// `SHA256SUMS.sig` is missing or does not verify. Unlike a network error, not worth
    /// retrying.
    Signature(SignatureError),
}

impl fmt::Display for ReleaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReleaseError::BadBase(base) => write!(f, "Not a download address: {base}"),
            ReleaseError::Status { url, status } => {
                write!(f, "Download failed: {url} answered HTTP {status}")
            }
            ReleaseError::Network { url, message } => {
                write!(f, "Download failed: {url}: {message}")
            }
            ReleaseError::Io { path, error } => write!(f, "{}: {error}", path.display()),
            ReleaseError::Sums(what) => write!(f, "{SUMS_FILE} is not valid: {what}"),
            ReleaseError::NotListed(name) => write!(f, "{name} is not listed in {SUMS_FILE}"),
            ReleaseError::Mismatch(name) => write!(f, "Checksum mismatch: {name}"),
            ReleaseError::Archive(what) => write!(f, "The web app archive is not valid: {what}"),
            ReleaseError::BadLatest { url, what } => write!(f, "{url} is not valid: {what}"),
            ReleaseError::NoLatestUrl => write!(
                f,
                "This test build has no .test-latest-url next to the executable"
            ),
            ReleaseError::Signature(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ReleaseError {}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> ReleaseError + '_ {
    move |error| ReleaseError::Io {
        path: path.to_path_buf(),
        error,
    }
}

/// The base to use: `env` (the test variable's value) when given, else the production base.
/// An empty `env` counts as not given. `env` must be an `http://` or `https://` URL; a trailing
/// `/` is dropped.
pub fn base_url_from(env: Option<&str>) -> Result<String, ReleaseError> {
    match env.filter(|v| !v.trim().is_empty()) {
        Some(base) => checked_base(base),
        None => Ok(PRODUCTION_RELEASE_BASE.to_string()),
    }
}

/// `base` without a trailing `/`, when it is an `http://` or `https://` URL.
fn checked_base(base: &str) -> Result<String, ReleaseError> {
    let trimmed = base.trim().trim_end_matches('/');
    let host = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"));
    if host.is_none_or(str::is_empty) {
        return Err(ReleaseError::BadBase(base.to_string()));
    }
    Ok(trimmed.to_string())
}

/// The base this build downloads from.
#[cfg(feature = "test-hooks")]
pub fn base_url() -> Result<String, ReleaseError> {
    base_url_from(std::env::var(TEST_RELEASE_BASE_ENV).ok().as_deref())
}

/// The base this build downloads from.
#[cfg(not(feature = "test-hooks"))]
pub fn base_url() -> Result<String, ReleaseError> {
    Ok(PRODUCTION_RELEASE_BASE.to_string())
}

/// The Ed25519 public key Releases are signed with. Fixed at build time; only a test build can
/// use another key (see `update_public_key`).
pub const PUBLIC_KEY: [u8; 32] = [
    0xd0, 0xd1, 0x85, 0xe8, 0x9b, 0xe6, 0x9d, 0xbf, 0x24, 0x99, 0x5e, 0xd6, 0x35, 0x7f, 0x2c, 0x15,
    0x3b, 0x65, 0xc1, 0x9e, 0x80, 0xe1, 0xc3, 0xa3, 0xbb, 0xec, 0x1a, 0xff, 0xa0, 0x4b, 0x53, 0x2b,
];

/// Why `SHA256SUMS.sig` was not accepted. None of these is worth retrying.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatureError {
    /// Not base64, or not 64 bytes once decoded.
    Malformed,
    /// The signature does not verify: signed with another key or for other bytes, or there is no
    /// valid key to check it with.
    Mismatch,
    /// The Release has no `SHA256SUMS.sig`.
    Missing,
}

impl fmt::Display for SignatureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SignatureError::Malformed => write!(f, "{SIG_FILE} is not a valid signature"),
            SignatureError::Mismatch => {
                write!(f, "The signature in {SIG_FILE} does not match {SUMS_FILE}")
            }
            SignatureError::Missing => write!(f, "The release has no {SIG_FILE}"),
        }
    }
}

impl std::error::Error for SignatureError {}

/// What a Release signs: `alweice-hub release v<version>\n`, then `SHA256SUMS` byte for byte.
/// The version is part of it, so an older Release's `SHA256SUMS` does not pass for a newer
/// version. Never change this: older builds could no longer verify newer Releases.
pub fn signing_message(version: &Version, sums: &[u8]) -> Vec<u8> {
    let mut message = format!("alweice-hub release v{version}\n").into_bytes();
    message.extend_from_slice(sums);
    message
}

/// Checks `sig_file_text` (the content of `SHA256SUMS.sig`: standard base64 of a 64-byte
/// signature, surrounding whitespace ignored) against `SHA256SUMS` of `version`, with `key`.
/// `key: None` or a key that is not a valid Ed25519 point never verifies.
pub fn verify_sums_signature_with(
    key: Option<[u8; 32]>,
    version: &Version,
    sums: &[u8],
    sig_file_text: &str,
) -> Result<(), SignatureError> {
    let bytes = BASE64
        .decode(sig_file_text.trim())
        .map_err(|_| SignatureError::Malformed)?;
    let bytes: [u8; 64] = bytes.try_into().map_err(|_| SignatureError::Malformed)?;
    let signature = Signature::from_bytes(&bytes);
    let key = key
        .and_then(|k| VerifyingKey::from_bytes(&k).ok())
        .ok_or(SignatureError::Mismatch)?;
    key.verify_strict(&signing_message(version, sums), &signature)
        .map_err(|_| SignatureError::Mismatch)
}

/// `verify_sums_signature_with` with the key this build uses.
pub fn verify_sums_signature(
    version: &Version,
    sums: &[u8],
    sig_file_text: &str,
) -> Result<(), SignatureError> {
    verify_sums_signature_with(update_public_key(), version, sums, sig_file_text)
}

/// The key this build checks Releases with. A test build uses the key in
/// `<executable>.test-update-key` (64 hex characters) and has none without that file, so nothing
/// verifies.
#[cfg(feature = "test-hooks")]
pub fn update_public_key() -> Option<[u8; 32]> {
    let text = test_sidecar_text("test-update-key")?;
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut key = [0u8; 32];
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(key)
}

/// The key this build checks Releases with: always `PUBLIC_KEY`.
#[cfg(not(feature = "test-hooks"))]
pub fn update_public_key() -> Option<[u8; 32]> {
    Some(PUBLIC_KEY)
}

/// The trimmed content of `<executable>.<ending>` next to this executable (for example
/// `alweice-hub.exe.test-update-key`); `None` when it is missing, unreadable, not UTF-8 or only
/// whitespace. Files, not environment variables: a core started in the background does not get
/// the test's environment.
#[cfg(feature = "test-hooks")]
fn test_sidecar_text(ending: &str) -> Option<String> {
    let mut name = std::env::current_exe().ok()?.into_os_string();
    name.push(".");
    name.push(ending);
    let text = fs::read_to_string(PathBuf::from(name)).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// A production build refuses `http://`, also as the target of a redirect. A test build allows
/// it, for the fake Release server.
const HTTPS_ONLY: bool = !cfg!(feature = "test-hooks");

/// rustls 0.23.48 marks ring's provider deprecated because it has no post-quantum key exchange.
/// ring is kept anyway: aws-lc-rs (the provider that has it) needs cmake and nasm to build, and
/// every file downloaded here is checked against `SHA256SUMS` before it is used.
#[allow(deprecated)]
fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// The host of an `http(s)://[user@]host[:port]/...` URL, without the port or `[]`.
fn url_host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split('/').next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    }
}

/// The proxy for a download from `host`: `https_proxy` (the `HTTPS_PROXY` / `https_proxy`
/// value), except for loopback hosts and hosts `no_proxy` (`NO_PROXY` / `no_proxy`: `*`, or
/// comma-separated names, each also matching its subdomains) lists. `ALL_PROXY` and
/// `HTTP_PROXY` are not used: every real download is https.
pub fn proxy_for(host: &str, https_proxy: Option<&str>, no_proxy: Option<&str>) -> Option<String> {
    let proxy = https_proxy.map(str::trim).filter(|p| !p.is_empty())?;
    let host = host.to_ascii_lowercase();
    if host == "localhost" || host == "::1" || host.starts_with("127.") {
        return None;
    }
    let listed = no_proxy
        .unwrap_or("")
        .split(',')
        .map(|entry| entry.trim().to_ascii_lowercase())
        .filter(|entry| !entry.is_empty())
        .any(|entry| {
            let name = entry.trim_start_matches("*.").trim_start_matches('.');
            entry == "*" || host == name || host.ends_with(&format!(".{name}"))
        });
    (!listed).then(|| proxy.to_string())
}

fn env_value(upper: &str, lower: &str) -> Option<String> {
    std::env::var(upper)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| std::env::var(lower).ok())
}

fn agent(url: &str, connect: Duration, total: Duration) -> Result<ureq::Agent, ReleaseError> {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(Arc::new(ring_provider()))
        .build();
    let proxy = proxy_for(
        url_host(url),
        env_value("HTTPS_PROXY", "https_proxy").as_deref(),
        env_value("NO_PROXY", "no_proxy").as_deref(),
    )
    .map(|p| {
        ureq::Proxy::new(&p).map_err(|e| ReleaseError::Network {
            url: url.to_string(),
            message: format!("HTTPS_PROXY {p} is not usable: {e}"),
        })
    })
    .transpose()?;
    Ok(ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(HTTPS_ONLY)
        .proxy(proxy)
        .timeout_connect(Some(connect))
        .timeout_global(Some(total))
        .build()
        .new_agent())
}

/// The error for a failed request: `Status` for an HTTP status ureq refuses (not 2xx),
/// `Network` for everything else.
fn request_error(url: &str) -> impl Fn(ureq::Error) -> ReleaseError + '_ {
    move |e| match e {
        ureq::Error::StatusCode(status) => ReleaseError::Status {
            url: url.to_string(),
            status,
        },
        other => ReleaseError::Network {
            url: url.to_string(),
            message: other.to_string(),
        },
    }
}

/// Where this build reads `latest.json` from: always `PRODUCTION_LATEST_URL`.
#[cfg(not(feature = "test-hooks"))]
pub fn latest_url() -> Option<String> {
    Some(PRODUCTION_LATEST_URL.to_string())
}

/// Where this build reads `latest.json` from. A test build uses the address in
/// `<executable>.test-latest-url` (it may be `http://`) and has none without that file, so it
/// never asks the real GitHub Pages.
#[cfg(feature = "test-hooks")]
pub fn latest_url() -> Option<String> {
    test_sidecar_text("test-latest-url")
}

/// The version of the latest release, from `latest_url()` with `LATEST_TIMEOUTS`. Without an
/// address (a test build without `.test-latest-url`) it fails with `NoLatestUrl` and sends no
/// request.
pub fn latest_version() -> Result<Version, ReleaseError> {
    let url = latest_url().ok_or(ReleaseError::NoLatestUrl)?;
    latest_version_from(&url, LATEST_TIMEOUTS)
}

/// Reads `{"version":"<major>.<minor>.<patch>"}` from `url` (one GET, no retry; other keys are
/// ignored). Only a hint of which version to fetch: nothing here trusts it beyond its format.
pub fn latest_version_from(url: &str, timeouts: LatestTimeouts) -> Result<Version, ReleaseError> {
    let mut response = agent(url, timeouts.connect, timeouts.total)?
        .get(url)
        .call()
        .map_err(request_error(url))?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(ReleaseError::Status {
            url: url.to_string(),
            status,
        });
    }
    let bytes = response
        .body_mut()
        .read_to_vec()
        .map_err(request_error(url))?;
    let bad = |what: String| ReleaseError::BadLatest {
        url: url.to_string(),
        what,
    };
    let text = String::from_utf8(bytes).map_err(|_| bad("not JSON".to_string()))?;
    let json: serde_json::Value =
        serde_json::from_str(&text).map_err(|_| bad("not JSON".to_string()))?;
    let value = json
        .as_object()
        .and_then(|object| object.get("version"))
        .ok_or_else(|| bad("no \"version\"".to_string()))?;
    let text = value
        .as_str()
        .ok_or_else(|| bad("\"version\" is not a string".to_string()))?;
    Version::parse(text)
        .ok_or_else(|| bad(format!("version {text} is not <major>.<minor>.<patch>")))
}

/// `<to_file>.part`: where the download goes until it is complete.
fn part_path(to_file: &Path) -> PathBuf {
    let mut name = to_file.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    to_file.with_file_name(name)
}

/// Downloads `<base>/v<version>/<name>` into the file `to_file`: written to `<to_file>.part`
/// first, renamed when complete, so `to_file` is never a partial download.
pub fn download_from(
    base: &str,
    version: &str,
    name: &str,
    to_file: &Path,
) -> Result<(), ReleaseError> {
    let base = checked_base(base)?;
    let url = format!("{base}/v{version}/{name}");
    let mut response = agent(&url, CONNECT_TIMEOUT, TOTAL_TIMEOUT)?
        .get(&url)
        .call()
        .map_err(request_error(&url))?;
    let part = part_path(to_file);
    let result = (|| {
        let mut out = File::create(&part).map_err(io_error(&part))?;
        // Streamed (read_to_vec stops at 10 MiB); reading is the network, writing the disk.
        let mut reader = response.body_mut().as_reader();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    return Err(ReleaseError::Network {
                        url: url.clone(),
                        message: e.to_string(),
                    });
                }
            };
            out.write_all(&buf[..n]).map_err(io_error(&part))?;
        }
        out.sync_all().map_err(io_error(&part))?;
        drop(out);
        fs::rename(&part, to_file).map_err(io_error(to_file))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

/// [`download_from`] the base this build uses.
pub fn download(version: &str, name: &str, to_file: &Path) -> Result<(), ReleaseError> {
    download_from(&base_url()?, version, name, to_file)
}

/// File name → SHA-256 (64 lowercase hex characters), as listed in a `SHA256SUMS`.
pub type Sha256Sums = BTreeMap<String, String>;

fn is_sums_line(line: &str) -> Option<(&str, &str)> {
    let hash = line.get(..64)?;
    let name = line.get(64..)?.strip_prefix("  ")?;
    let hash_ok = hash
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    let name_ok = !name.is_empty() && !name.starts_with([' ', '*']) && !name.contains(['\r', '\n']);
    (hash_ok && name_ok).then_some((hash, name))
}

/// Reads a `SHA256SUMS`: every line is exactly `<64 lowercase hex>  <name>` (two spaces, no `*`
/// binary marker); empty lines are skipped; a name listed twice is an error.
pub fn parse_sha256sums(text: &str) -> Result<Sha256Sums, ReleaseError> {
    let mut sums = Sha256Sums::new();
    for (index, line) in text.split('\n').enumerate() {
        if line.is_empty() {
            continue;
        }
        let (hash, name) = is_sums_line(line).ok_or_else(|| {
            ReleaseError::Sums(format!("line {} is not <sha256>  <name>", index + 1))
        })?;
        if sums.insert(name.to_string(), hash.to_string()).is_some() {
            return Err(ReleaseError::Sums(format!("{name} is listed twice")));
        }
    }
    Ok(sums)
}

/// The SHA-256 of a file, as 64 lowercase hex characters.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// Checks `file` against the line for `name` in `sums`. When it does not match, or `name` is not
/// listed, the file is deleted, so it cannot be installed by mistake.
pub fn verify(file: &Path, name: &str, sums: &Sha256Sums) -> Result<(), ReleaseError> {
    let Some(expected) = sums.get(name) else {
        let _ = fs::remove_file(file);
        return Err(ReleaseError::NotListed(name.to_string()));
    };
    let actual = sha256_file(file).map_err(io_error(file))?;
    if &actual != expected {
        let _ = fs::remove_file(file);
        return Err(ReleaseError::Mismatch(name.to_string()));
    }
    Ok(())
}

/// [`download_verified_from`] the base and with the key this build uses.
pub fn download_verified(
    version: &Version,
    required: &[&str],
    optional: &[&str],
    dir: &Path,
) -> Result<(), ReleaseError> {
    download_verified_from(
        &base_url()?,
        update_public_key(),
        version,
        required,
        optional,
        dir,
    )
}

/// Downloads `SHA256SUMS` and `SHA256SUMS.sig` of `version` into `dir` (which must exist) and
/// checks the signature with `key`; only then downloads `required` and `optional` (an
/// `optional` file the Release does not have is skipped), each under its Release name, and
/// checks each against `SHA256SUMS`. `Ok` only when everything passed.
///
/// No other file is downloaded when the signature does not verify. A missing `SHA256SUMS` is a
/// `Status` error, a missing `SHA256SUMS.sig` is `Signature(Missing)`. On failure the files
/// downloaded so far stay in `dir` (a file that fails its check is deleted); clearing `dir` is
/// the caller's job.
pub fn download_verified_from(
    base: &str,
    key: Option<[u8; 32]>,
    version: &Version,
    required: &[&str],
    optional: &[&str],
    dir: &Path,
) -> Result<(), ReleaseError> {
    let tag = version.to_string();
    let get = |name: &str| download_from(base, &tag, name, &dir.join(name));

    get(SUMS_FILE)?;
    get(SIG_FILE).map_err(|e| match e {
        ReleaseError::Status { status: 404, .. } => {
            ReleaseError::Signature(SignatureError::Missing)
        }
        other => other,
    })?;
    let sums_path = dir.join(SUMS_FILE);
    let sig_path = dir.join(SIG_FILE);
    let sums_bytes = fs::read(&sums_path).map_err(io_error(&sums_path))?;
    let sig_bytes = fs::read(&sig_path).map_err(io_error(&sig_path))?;
    let sig_text = String::from_utf8(sig_bytes)
        .map_err(|_| ReleaseError::Signature(SignatureError::Malformed))?;
    verify_sums_signature_with(key, version, &sums_bytes, &sig_text)
        .map_err(ReleaseError::Signature)?;

    let sums_text =
        String::from_utf8(sums_bytes).map_err(|_| ReleaseError::Sums("not UTF-8".to_string()))?;
    let sums = parse_sha256sums(&sums_text)?;
    for name in required {
        get(name)?;
        verify(&dir.join(name), name, &sums)?;
    }
    for name in optional {
        match get(name) {
            Ok(()) => verify(&dir.join(name), name, &sums)?,
            Err(ReleaseError::Status { status: 404, .. }) => {}
            Err(other) => return Err(other),
        }
    }
    Ok(())
}

/// What an archive entry is allowed to be.
enum Kind {
    File,
    Dir,
}

/// The parts of an entry's path, or why it may not be unpacked: no absolute path, no `..`, no
/// drive letter or `:`, no `\`. `.` and empty parts are dropped.
fn safe_parts(raw: &[u8]) -> Result<Vec<String>, String> {
    let path = std::str::from_utf8(raw).map_err(|_| "a path that is not UTF-8".to_string())?;
    if path.starts_with('/') {
        return Err(format!("an absolute path: {path}"));
    }
    if path.contains('\\') || path.contains(':') {
        return Err(format!("a path with \\ or a drive letter: {path}"));
    }
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => return Err(format!("a path with ..: {path}")),
            other => parts.push(other.to_string()),
        }
    }
    Ok(parts)
}

fn open_archive(tar_gz: &Path) -> Result<Archive<GzDecoder<File>>, ReleaseError> {
    let file = File::open(tar_gz).map_err(io_error(tar_gz))?;
    Ok(Archive::new(GzDecoder::new(file)))
}

fn archive_error(tar_gz: &Path) -> impl Fn(io::Error) -> ReleaseError + '_ {
    move |e| ReleaseError::Archive(format!("{}: {e}", tar_gz.display()))
}

/// Every entry of the archive, checked; nothing is written. Any entry that is not a plain file or
/// folder, or whose path leaves the folder, fails the whole archive.
fn checked_entries(tar_gz: &Path) -> Result<Vec<(Vec<String>, Kind)>, ReleaseError> {
    let mut archive = open_archive(tar_gz)?;
    let mut entries = Vec::new();
    for entry in archive.entries().map_err(archive_error(tar_gz))? {
        let entry = entry.map_err(archive_error(tar_gz))?;
        let parts = safe_parts(&entry.path_bytes()).map_err(ReleaseError::Archive)?;
        let kind = match entry.header().entry_type() {
            EntryType::Regular => Kind::File,
            EntryType::Directory => Kind::Dir,
            other => {
                return Err(ReleaseError::Archive(format!(
                    "{} is a {other:?}, not a file or a folder",
                    parts.join("/")
                )));
            }
        };
        if parts.is_empty() && matches!(kind, Kind::File) {
            return Err(ReleaseError::Archive("a file without a name".to_string()));
        }
        entries.push((parts, kind));
    }
    Ok(entries)
}

/// Unpacks the web app archive (`alweice-web.tar.gz`) into `to`, which must be missing or empty.
///
/// Every entry is checked before anything is written (`tar`'s own `unpack_in` silently skips a
/// `..` path instead of failing): only plain files and folders, only relative paths without `..`,
/// drive letters or `\`. One bad entry fails the whole archive and nothing is written. When
/// writing itself fails (disk full, a file where a folder should be), what was written is removed
/// again: the folders this call created go, and a `to` that was there empty is emptied again.
pub fn extract_web(tar_gz: &Path, to: &Path) -> Result<(), ReleaseError> {
    let existed = to.exists();
    if existed {
        let mut existing = fs::read_dir(to).map_err(io_error(to))?;
        if existing.next().is_some() {
            return Err(ReleaseError::Io {
                path: to.to_path_buf(),
                error: io::Error::new(io::ErrorKind::AlreadyExists, "the folder is not empty"),
            });
        }
    }
    let checked = checked_entries(tar_gz)?;
    // The outermost folder this call creates, so a failure removes exactly what it made.
    let created = to
        .ancestors()
        .take_while(|dir| !dir.as_os_str().is_empty() && !dir.exists())
        .last()
        .map(Path::to_path_buf);
    fs::create_dir_all(to).map_err(io_error(to))?;
    let result = write_entries(tar_gz, to, checked);
    if result.is_err() {
        match &created {
            Some(dir) => {
                let _ = fs::remove_dir_all(dir);
            }
            // `to` was there and empty: empty it again, keeping the folder itself.
            None => {
                for entry in fs::read_dir(to).into_iter().flatten().flatten() {
                    let path = entry.path();
                    let _ = if entry.file_type().is_ok_and(|t| t.is_dir()) {
                        fs::remove_dir_all(&path)
                    } else {
                        fs::remove_file(&path)
                    };
                }
            }
        }
    }
    result
}

fn write_entries(
    tar_gz: &Path,
    to: &Path,
    checked: Vec<(Vec<String>, Kind)>,
) -> Result<(), ReleaseError> {
    let mut archive = open_archive(tar_gz)?;
    let entries = archive.entries().map_err(archive_error(tar_gz))?;
    for (entry, (parts, kind)) in entries.zip(checked) {
        let mut entry = entry.map_err(archive_error(tar_gz))?;
        let target = parts.iter().fold(to.to_path_buf(), |p, part| p.join(part));
        match kind {
            Kind::Dir => fs::create_dir_all(&target).map_err(io_error(&target))?,
            Kind::File => {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent).map_err(io_error(parent))?;
                }
                let mut out = File::create(&target).map_err(io_error(&target))?;
                io::copy(&mut entry, &mut out).map_err(archive_error(tar_gz))?;
                out.flush().map_err(io_error(&target))?;
            }
        }
    }
    Ok(())
}
