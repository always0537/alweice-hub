//! `cargo xtask web-tarball --version <v> --out <file>`: `alweice-web.tar.gz` from the web app
//! already built in `web/dist` (the workflow runs `npm ci` and `npm run build` first), plus a
//! `version.txt` holding `<v>`. The archive's root is the web app itself (`index.html`,
//! `assets/`, `version.txt`), with no folder around it.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::GzEncoder;
use tar::{Builder, EntryType, Header};

use crate::{repo_root, version};

pub const VERSION_FILE: &str = "version.txt";

/// Every file under `dir`, as `/`-separated paths relative to `dir`, sorted.
fn files(dir: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let kind = entry.file_type()?;
        if kind.is_dir() {
            files(&entry.path(), &rel, out)?;
        } else if kind.is_file() {
            out.push((rel, entry.path()));
        } else {
            return Err(io::Error::other(format!(
                "{} is neither a file nor a folder",
                entry.path().display()
            )));
        }
    }
    Ok(())
}

/// A header with fixed owner, mode and time, so the same input gives the same archive.
fn header(size: u64) -> Header {
    let mut h = Header::new_gnu();
    h.set_entry_type(EntryType::Regular);
    h.set_size(size);
    h.set_mode(0o644);
    h.set_uid(0);
    h.set_gid(0);
    h.set_mtime(0);
    h
}

/// Packs `dist` and a `version.txt` into the gzipped tar `out`.
pub fn web_tarball(dist: &Path, version: &str, out: &Path) -> Result<(), String> {
    version::check_arg(version)?;
    if !dist.join("index.html").is_file() {
        return Err(format!(
            "{} has no index.html; build the web app first (npm ci && npm run build in web/)",
            dist.display()
        ));
    }
    let mut list = Vec::new();
    files(dist, "", &mut list).map_err(|e| format!("Cannot read {}: {e}", dist.display()))?;
    list.retain(|(rel, _)| rel != VERSION_FILE);
    list.sort();
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;
    }
    let file = File::create(out).map_err(|e| format!("Cannot create {}: {e}", out.display()))?;
    let mut builder = Builder::new(GzEncoder::new(file, Compression::best()));
    let fail = |e: io::Error| format!("Cannot write {}: {e}", out.display());
    for (rel, path) in &list {
        let bytes = fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        builder
            .append_data(&mut header(bytes.len() as u64), rel, bytes.as_slice())
            .map_err(fail)?;
    }
    let text = format!("{version}\n");
    builder
        .append_data(
            &mut header(text.len() as u64),
            VERSION_FILE,
            text.as_bytes(),
        )
        .map_err(fail)?;
    builder
        .into_inner()
        .and_then(GzEncoder::finish)
        .map_err(fail)?;
    Ok(())
}

pub const USAGE: &str = "Usage: cargo xtask web-tarball --version <x.y.z> --out <file>";

pub fn run(args: &[String]) -> bool {
    let result = match args {
        [a, version, b, out] if a == "--version" && b == "--out" => web_tarball(
            &repo_root().join("web").join("dist"),
            version,
            Path::new(out),
        ),
        [a, out, b, version] if a == "--out" && b == "--version" => web_tarball(
            &repo_root().join("web").join("dist"),
            version,
            Path::new(out),
        ),
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(()) => true,
        Err(e) => {
            eprintln!("web-tarball: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use flate2::read::GzDecoder;

    use super::*;

    fn fake_dist() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("index.html"), "<html>").unwrap();
        fs::write(dir.path().join(VERSION_FILE), "old").unwrap();
        fs::create_dir_all(dir.path().join("assets")).unwrap();
        fs::write(dir.path().join("assets").join("app.js"), "js").unwrap();
        dir
    }

    fn entries(tar_gz: &Path) -> Vec<(String, String)> {
        let mut archive = tar::Archive::new(GzDecoder::new(File::open(tar_gz).unwrap()));
        archive
            .entries()
            .unwrap()
            .map(|e| {
                let mut e = e.unwrap();
                let path = e.path().unwrap().to_string_lossy().replace('\\', "/");
                let mut text = String::new();
                e.read_to_string(&mut text).unwrap();
                (path, text)
            })
            .collect()
    }

    #[test]
    fn the_web_app_is_the_root_of_the_archive() {
        let dist = fake_dist();
        let out = tempfile::tempdir().unwrap();
        let tar_gz = out.path().join("alweice-web.tar.gz");
        web_tarball(dist.path(), "0.3.1", &tar_gz).unwrap();
        assert_eq!(
            entries(&tar_gz),
            [
                ("assets/app.js".to_string(), "js".to_string()),
                ("index.html".to_string(), "<html>".to_string()),
                ("version.txt".to_string(), "0.3.1\n".to_string()),
            ]
        );
    }

    /// What `web install` will do with it: `hub_client::release::extract_web` takes it.
    #[test]
    fn hub_client_unpacks_it() {
        let dist = fake_dist();
        let out = tempfile::tempdir().unwrap();
        let tar_gz = out.path().join("alweice-web.tar.gz");
        web_tarball(dist.path(), "0.3.1", &tar_gz).unwrap();
        let to = out.path().join("web");
        hub_client::release::extract_web(&tar_gz, &to).unwrap();
        assert_eq!(
            fs::read_to_string(to.join("version.txt")).unwrap(),
            "0.3.1\n"
        );
        assert!(to.join("index.html").is_file());
        assert!(to.join("assets").join("app.js").is_file());
    }

    #[test]
    fn no_dist_fails() {
        let empty = tempfile::tempdir().unwrap();
        let out = empty.path().join("w.tar.gz");
        let err = web_tarball(&empty.path().join("dist"), "0.3.1", &out).unwrap_err();
        assert!(err.contains("build the web app first"), "{err}");
        assert!(!out.exists());
        assert!(web_tarball(fake_dist().path(), "v0.3.1", &out).is_err());
    }
}
