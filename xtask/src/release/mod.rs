//! `cargo xtask release <step>`: the steps of `.github/workflows/release.yml` that are more than
//! a `gh` call, so they can be tested here.
//!
//! - `verify --tag <t>`: the tag is `v<x>.<y>.<z>` and equals the Cargo workspace and
//!   `web/package.json` versions. (That the tag is on `master` the workflow checks with
//!   `git merge-base --is-ancestor`.)
//! - `is-latest --version <v> --published-json <file>`: prints `true` when `<v>` is larger than
//!   every published `v<x>.<y>.<z>` Release, else `false`.
//! - `sha256sums <folder>`: prints the `SHA256SUMS` of the files in the folder, leaving out
//!   `SHA256SUMS` and `SHA256SUMS.sig`.
//! - `sign --version <v> <SHA256SUMS>`: prints `SHA256SUMS.sig`, signed with the Ed25519 key in
//!   the environment variable `UPDATE_SIGNING_KEY` (PKCS#8 PEM), after checking the signature
//!   with the public key built into hub-client.
//! - `pages-site --scripts <folder> --out <folder> --version <v>`: the whole GitHub Pages site:
//!   the two install scripts, an `index.html` and `latest.json` (`{"version":"<v>"}`).
//! - `smoke <executable> --version <v>`: the build's smoke test.

mod smoke;

use std::fs;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use ed25519_dalek::pkcs8::DecodePrivateKey;
use ed25519_dalek::{Signer, SigningKey, VerifyingKey};
use hub_client::release::signing_message;
use hub_client::version::Version;
use sha2::{Digest, Sha256};

use crate::{repo_root, version};

pub const SUMS_FILE: &str = "SHA256SUMS";

/// The page `index.html` of the Pages site points to.
pub const README_URL: &str = "https://github.com/always0537/alweice-hub#readme";

/// The checks before anything is built: the tag's form and the three versions.
pub fn verify_tag(tag: &str, root: &Path) -> Result<String, String> {
    if version::from_tag(tag).is_none() {
        return Err(format!(
            "Tag {tag} is not v<major>.<minor>.<patch>; only those are released"
        ));
    }
    let workspace = version::check_versions(root)?;
    let wanted = &tag[1..];
    if workspace != wanted {
        return Err(format!(
            "Tag {tag} does not match the version {workspace} of the Cargo workspace and \
             web/package.json"
        ));
    }
    Ok(workspace)
}

/// Whether `version` becomes the latest Release: larger than every published
/// `v<x>.<y>.<z>` tag other than its own. Other tags (`desktop-v*`, pre-releases) do not count.
/// `published_json` is `gh release list --json tagName`.
pub fn is_latest(version: &str, published_json: &str) -> Result<bool, String> {
    let mine = Version::parse(version)
        .ok_or_else(|| format!("--version {version} is not <major>.<minor>.<patch>"))?;
    let list: serde_json::Value = serde_json::from_str(published_json)
        .map_err(|e| format!("The published list is not JSON: {e}"))?;
    let releases = list
        .as_array()
        .ok_or("The published list is not a JSON array")?;
    let own = format!("v{version}");
    let mut others = releases
        .iter()
        .filter_map(|r| r["tagName"].as_str())
        .filter(|tag| *tag != own)
        .filter_map(|tag| tag.strip_prefix('v').and_then(Version::parse));
    Ok(others.all(|other| mine > other))
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `<sha256>  <name>` for every file in `dir` except `SHA256SUMS` and `SHA256SUMS.sig` (the
/// signature of `SHA256SUMS`), sorted by name, LF endings.
pub fn sha256sums(dir: &Path) -> Result<String, String> {
    let mut lines = Vec::new();
    for entry in fs::read_dir(dir).map_err(|e| format!("Cannot read {}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == SUMS_FILE || name == hub_client::release::SIG_FILE {
            continue;
        }
        let path = entry.path();
        if !path.is_file() {
            return Err(format!("{} is not a file", path.display()));
        }
        let bytes = fs::read(&path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        lines.push((name, sha256_hex(&bytes)));
    }
    if lines.is_empty() {
        return Err(format!("No files in {}", dir.display()));
    }
    lines.sort();
    Ok(lines
        .iter()
        .map(|(name, hex)| format!("{hex}  {name}\n"))
        .collect())
}

/// The environment variable `sign` reads the release signing key from.
pub const SIGNING_KEY_VAR: &str = "UPDATE_SIGNING_KEY";

/// The value of `UPDATE_SIGNING_KEY`, trimmed (a pasted secret often ends in an extra line,
/// which the PEM parser rejects). Missing, empty and blank are all "not set".
fn signing_key_text(value: Option<&str>) -> Result<&str, String> {
    match value.map(str::trim) {
        Some(text) if !text.is_empty() => Ok(text),
        _ => Err(format!(
            "{SIGNING_KEY_VAR} is not set; put the release signing key (Ed25519, PKCS#8 PEM) in \
             the release environment's secret"
        )),
    }
}

/// The content of `SHA256SUMS.sig` for `sums` (the bytes of `SHA256SUMS`) of `version`: the
/// standard base64 of the Ed25519 signature of `signing_message`, then `\n`. Signed with
/// `key_pem` (PKCS#8 PEM), then checked with `public_key`; a signature that does not verify
/// with it is an error, so a wrong key never yields a signature. No error holds any of
/// `key_pem`.
pub fn sign(
    version: &str,
    sums: &[u8],
    key_pem: &str,
    public_key: &[u8; 32],
) -> Result<String, String> {
    version::check_arg(version)?;
    let version = Version::parse(version)
        .ok_or_else(|| format!("--version {version} is not <major>.<minor>.<patch>"))?;
    let key = SigningKey::from_pkcs8_pem(key_pem.trim()).map_err(|e| {
        format!("{SIGNING_KEY_VAR} is not an Ed25519 private key in PKCS#8 PEM: {e}")
    })?;
    let message = signing_message(&version, sums);
    let signature = key.sign(&message);
    let verifies = VerifyingKey::from_bytes(public_key)
        .is_ok_and(|public| public.verify_strict(&message, &signature).is_ok());
    if !verifies {
        return Err(format!(
            "The signature does not verify with the public key built into hub-client \
             (release::PUBLIC_KEY); {SIGNING_KEY_VAR} holds another key"
        ));
    }
    Ok(format!("{}\n", BASE64.encode(signature.to_bytes())))
}

/// `sign`, checked with the public key every build of hub-client verifies Releases with.
pub fn sign_release(version: &str, sums: &[u8], key_pem: &str) -> Result<String, String> {
    sign(version, sums, key_pem, &hub_client::release::PUBLIC_KEY)
}

pub const SCRIPT_NAMES: [&str; 2] = ["install.ps1", "install.sh"];

fn index_html() -> String {
    format!(
        "<!doctype html>\n<meta charset=\"utf-8\">\n<title>Alweice Hub</title>\n\
         <p><a href=\"{README_URL}\">Alweice Hub: how to install</a></p>\n"
    )
}

/// The file of the Pages site that names the latest release.
pub const LATEST_FILE: &str = "latest.json";

/// `{"version":"<version>"}`, no line ending: what `latest.json` holds.
fn latest_json(version: &str) -> String {
    serde_json::json!({ "version": version }).to_string()
}

/// The Pages site in `out` (missing or empty), for the release `version` (`<x>.<y>.<z>`). Four
/// files: the two install scripts from `scripts`, as they are; an `index.html` pointing to the
/// README; and `latest.json` naming `version`. The version is checked before `out` is created.
pub fn pages_site(scripts: &Path, out: &Path, version: &str) -> Result<(), String> {
    version::check_arg(version)?;
    if out.exists()
        && fs::read_dir(out)
            .map_err(|e| format!("Cannot read {}: {e}", out.display()))?
            .next()
            .is_some()
    {
        return Err(format!("{} is not empty", out.display()));
    }
    fs::create_dir_all(out).map_err(|e| format!("Cannot create {}: {e}", out.display()))?;
    for name in SCRIPT_NAMES {
        let from = scripts.join(name);
        fs::copy(&from, out.join(name))
            .map_err(|e| format!("Cannot copy {}: {e}", from.display()))?;
    }
    fs::write(out.join("index.html"), index_html())
        .map_err(|e| format!("Cannot write index.html: {e}"))?;
    fs::write(out.join(LATEST_FILE), latest_json(version))
        .map_err(|e| format!("Cannot write {LATEST_FILE}: {e}"))?;
    Ok(())
}

/// `--name value` pairs and the other arguments.
fn options<'a>(
    args: &'a [String],
    names: &[&str],
) -> Result<(Vec<Option<&'a str>>, Vec<&'a str>), String> {
    let mut values = vec![None; names.len()];
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match names.iter().position(|n| n == arg) {
            Some(i) => {
                values[i] = Some(
                    it.next()
                        .ok_or_else(|| format!("{arg} needs a value"))?
                        .as_str(),
                );
            }
            None if arg.starts_with("--") => return Err(format!("Unexpected argument {arg}")),
            None => rest.push(arg.as_str()),
        }
    }
    Ok((values, rest))
}

pub const USAGE: &str = "Usage:
  cargo xtask release verify --tag <vX.Y.Z>
  cargo xtask release is-latest --version <x.y.z> --published-json <file>
  cargo xtask release sha256sums <folder>
  cargo xtask release sign --version <x.y.z> <SHA256SUMS>
  cargo xtask release pages-site --scripts <folder> --out <folder> --version <x.y.z>
  cargo xtask release smoke <executable> --version <x.y.z>";

fn dispatch(args: &[String]) -> Result<(), String> {
    let Some((step, rest)) = args.split_first() else {
        return Err(USAGE.to_string());
    };
    match step.as_str() {
        "verify" => {
            let (v, extra) = options(rest, &["--tag"])?;
            let (Some(tag), []) = (v[0], extra.as_slice()) else {
                return Err(USAGE.to_string());
            };
            let version = verify_tag(tag, &repo_root())?;
            println!("Tag {tag} matches the workspace and web/package.json ({version})");
            Ok(())
        }
        "is-latest" => {
            let (v, extra) = options(rest, &["--version", "--published-json"])?;
            let (Some(version), Some(file), []) = (v[0], v[1], extra.as_slice()) else {
                return Err(USAGE.to_string());
            };
            let json = fs::read_to_string(file).map_err(|e| format!("Cannot read {file}: {e}"))?;
            println!("{}", is_latest(version, &json)?);
            Ok(())
        }
        "sha256sums" => {
            let [dir] = rest else {
                return Err(USAGE.to_string());
            };
            print!("{}", sha256sums(Path::new(dir))?);
            Ok(())
        }
        "sign" => {
            let (v, extra) = options(rest, &["--version"])?;
            let (Some(version), [file]) = (v[0], extra.as_slice()) else {
                return Err(USAGE.to_string());
            };
            let sums = fs::read(file).map_err(|e| format!("Cannot read {file}: {e}"))?;
            let value = std::env::var(SIGNING_KEY_VAR).ok();
            let key_pem = signing_key_text(value.as_deref())?;
            // Nothing on stdout unless signing worked: it becomes SHA256SUMS.sig.
            print!("{}", sign_release(version, &sums, key_pem)?);
            Ok(())
        }
        "pages-site" => {
            let (v, extra) = options(rest, &["--scripts", "--out", "--version"])?;
            let (Some(scripts), Some(out), Some(version), []) =
                (v[0], v[1], v[2], extra.as_slice())
            else {
                return Err(USAGE.to_string());
            };
            pages_site(Path::new(scripts), Path::new(out), version)
        }
        "smoke" => {
            let (v, extra) = options(rest, &["--version"])?;
            let (Some(version), [exe]) = (v[0], extra.as_slice()) else {
                return Err(USAGE.to_string());
            };
            smoke::run(&PathBuf::from(exe), version)
        }
        _ => Err(USAGE.to_string()),
    }
}

pub fn run(args: &[String]) -> bool {
    match dispatch(args) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("release: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests;
