use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use ed25519_dalek::{Signature, VerifyingKey};
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use tar::{Archive, EntryType};

use crate::version::Version;

pub const PRODUCTION_RELEASE_BASE: &str =
    "https://github.com/always0537/alweice-hub/releases/download";

pub const SUMS_FILE: &str = "SHA256SUMS";

pub const SIG_FILE: &str = "SHA256SUMS.sig";

#[cfg(feature = "test-hooks")]
pub const TEST_RELEASE_BASE_ENV: &str = "HUB_TEST_RELEASE_BASE";

pub const PRODUCTION_LATEST_URL: &str = "https://always0537.github.io/alweice-hub/latest.json";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatestTimeouts {
    pub connect: Duration,
    pub total: Duration,
}

pub const LATEST_TIMEOUTS: LatestTimeouts = LatestTimeouts {
    connect: Duration::from_secs(10),
    total: Duration::from_secs(20),
};

#[derive(Debug)]
pub enum ReleaseError {
    BadBase(String),
    Status { url: String, status: u16 },
    Network { url: String, message: String },
    Io { path: PathBuf, error: io::Error },
    Sums(String),
    NotListed(String),
    Mismatch(String),
    Archive(String),
    BadLatest { url: String, what: String },
    NoLatestUrl,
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

pub fn base_url_from(env: Option<&str>) -> Result<String, ReleaseError> {
    match env.filter(|v| !v.trim().is_empty()) {
        Some(base) => checked_base(base),
        None => Ok(PRODUCTION_RELEASE_BASE.to_string()),
    }
}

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

#[cfg(feature = "test-hooks")]
pub fn base_url() -> Result<String, ReleaseError> {
    base_url_from(std::env::var(TEST_RELEASE_BASE_ENV).ok().as_deref())
}

#[cfg(not(feature = "test-hooks"))]
pub fn base_url() -> Result<String, ReleaseError> {
    Ok(PRODUCTION_RELEASE_BASE.to_string())
}

pub const PUBLIC_KEY: [u8; 32] = [
    0xd0, 0xd1, 0x85, 0xe8, 0x9b, 0xe6, 0x9d, 0xbf, 0x24, 0x99, 0x5e, 0xd6, 0x35, 0x7f, 0x2c, 0x15,
    0x3b, 0x65, 0xc1, 0x9e, 0x80, 0xe1, 0xc3, 0xa3, 0xbb, 0xec, 0x1a, 0xff, 0xa0, 0x4b, 0x53, 0x2b,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatureError {
    Malformed,
    Mismatch,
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

/// Never change this: older versions could no longer verify newer Releases.
pub fn signing_message(version: &Version, sums: &[u8]) -> Vec<u8> {
    let mut message = format!("alweice-hub release v{version}\n").into_bytes();
    message.extend_from_slice(sums);
    message
}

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

pub fn verify_sums_signature(
    version: &Version,
    sums: &[u8],
    sig_file_text: &str,
) -> Result<(), SignatureError> {
    verify_sums_signature_with(update_public_key(), version, sums, sig_file_text)
}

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

#[cfg(not(feature = "test-hooks"))]
pub fn update_public_key() -> Option<[u8; 32]> {
    Some(PUBLIC_KEY)
}

#[cfg(feature = "test-hooks")]
fn test_sidecar_text(ending: &str) -> Option<String> {
    let mut name = std::env::current_exe().ok()?.into_os_string();
    name.push(".");
    name.push(ending);
    let text = fs::read_to_string(PathBuf::from(name)).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

pub use hub_http::proxy_for;

fn agent(url: &str, connect: Duration, total: Duration) -> Result<ureq::Agent, ReleaseError> {
    hub_http::agent(url, connect, total).map_err(|message| ReleaseError::Network {
        url: url.to_string(),
        message,
    })
}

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

#[cfg(not(feature = "test-hooks"))]
pub fn latest_url() -> Option<String> {
    Some(PRODUCTION_LATEST_URL.to_string())
}

#[cfg(feature = "test-hooks")]
pub fn latest_url() -> Option<String> {
    test_sidecar_text("test-latest-url")
}

pub fn latest_version() -> Result<Version, ReleaseError> {
    let url = latest_url().ok_or(ReleaseError::NoLatestUrl)?;
    latest_version_from(&url, LATEST_TIMEOUTS)
}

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

fn part_path(to_file: &Path) -> PathBuf {
    let mut name = to_file.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    to_file.with_file_name(name)
}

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
        // Streamed: `read_to_vec` stops at 10 MiB.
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

pub fn download(version: &str, name: &str, to_file: &Path) -> Result<(), ReleaseError> {
    download_from(&base_url()?, version, name, to_file)
}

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
    let sums = verified_sums(dir, key, version)?;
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

pub fn verify_folder(
    dir: &Path,
    key: Option<[u8; 32]>,
    version: &Version,
    required: &[&str],
) -> Result<(), ReleaseError> {
    let sums = verified_sums(dir, key, version)?;
    for name in required {
        verify(&dir.join(name), name, &sums)?;
    }
    for entry in fs::read_dir(dir).map_err(io_error(dir))? {
        let name = entry.map_err(io_error(dir))?.file_name();
        let name = name.to_string_lossy();
        let checked = [SUMS_FILE, SIG_FILE].contains(&&*name) || required.contains(&&*name);
        if !checked {
            verify(&dir.join(&*name), &name, &sums)?;
        }
    }
    Ok(())
}

fn verified_sums(
    dir: &Path,
    key: Option<[u8; 32]>,
    version: &Version,
) -> Result<Sha256Sums, ReleaseError> {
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
    parse_sha256sums(&sums_text)
}

pub fn release_sums_from(
    base: &str,
    key: Option<[u8; 32]>,
    version: &Version,
    cache: &Path,
) -> Result<Sha256Sums, ReleaseError> {
    let dir = cache.join(version.to_string());
    if let Ok(sums) = verified_sums(&dir, key, version) {
        return Ok(sums);
    }
    fs::create_dir_all(&dir).map_err(io_error(&dir))?;
    download_verified_from(base, key, version, &[], &[], &dir)?;
    verified_sums(&dir, key, version)
}

pub fn executable_hashes(sums: &Sha256Sums) -> Vec<String> {
    sums.iter()
        .filter(|(name, _)| name.starts_with("alweice-hub-"))
        .map(|(_, hash)| hash.clone())
        .collect()
}

enum Kind {
    File,
    Dir,
}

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

/// `tar`'s own `unpack_in` silently skips a `..` path instead of failing.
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

#[cfg(all(test, feature = "test-hooks"))]
mod tests;
