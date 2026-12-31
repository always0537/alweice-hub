#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{Resp, TestCore, sign_in};

const VIA: (&str, &str) = ("X-Alweice-Via", "browser");

fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn core() -> (TestCore, String) {
    let c = common::start();
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

fn url(path: &Path) -> String {
    format!(
        "/api/files/download?path={}",
        encode(&path.to_string_lossy())
    )
}

fn download(c: &TestCore, cookie: &str, path: &Path) -> Resp {
    c.req("GET", &url(path), &[("Cookie", cookie)], None)
}

fn assert_no_store(r: &Resp, what: &str) {
    assert_eq!(r.all("cache-control"), ["no-store"], "{what}");
}

fn file(c: &TestCore, name: &str, bytes: &[u8]) -> PathBuf {
    let path = c.home().join(name);
    fs::write(&path, bytes).unwrap();
    path
}

fn binary() -> Vec<u8> {
    (0..1024 * 1024 + 4097u32)
        .map(|i| (i.wrapping_mul(31) % 256) as u8)
        .collect()
}

#[test]
fn only_a_browser_downloads() {
    let (c, cookie) = core();
    let path = file(&c, "a.txt", b"abc");
    let bearer = c.bearer();
    let r = c.req("GET", &url(&path), &[("Authorization", &bearer)], None);
    assert_eq!(
        (r.status, r.code().as_str()),
        (403, "BROWSER_ONLY"),
        "{}",
        r.body
    );
    let r = c.req("GET", &url(&path), &[("Authorization", &bearer), VIA], None);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.bytes, b"abc");
    let r = c.req("GET", &url(&path), &[], None);
    assert_eq!(r.status, 401, "{}", r.body);
    let r = download(&c, &cookie, &path);
    assert_eq!(r.status, 200, "{}", r.body);
}

fn unzip(bytes: &[u8]) -> Vec<(String, Option<Vec<u8>>)> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..archive.len())
        .map(|i| {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            if entry.is_dir() {
                (name, None)
            } else {
                let mut out = Vec::new();
                std::io::Read::read_to_end(&mut entry, &mut out).unwrap();
                (name, Some(out))
            }
        })
        .collect()
}

fn unzipped_file(bytes: &[u8], name: &str) -> Option<Vec<u8>> {
    unzip(bytes)
        .into_iter()
        .find(|(n, _)| n == name)
        .and_then(|(_, b)| b)
}

fn on_disk(root: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, Option<Vec<u8>>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            if entry.file_type().unwrap().is_dir() {
                out.push((format!("{name}/"), None));
                walk(&entry.path(), &format!("{name}/"), out);
            } else {
                out.push((name, Some(fs::read(entry.path()).unwrap())));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, "", &mut out);
    out.sort();
    out
}

fn sorted(mut v: Vec<(String, Option<Vec<u8>>)>) -> Vec<(String, Option<Vec<u8>>)> {
    v.sort();
    v
}

fn project(c: &TestCore) -> PathBuf {
    let dir = c.home().join("proj");
    fs::create_dir_all(dir.join("src/deep")).unwrap();
    fs::create_dir_all(dir.join("empty")).unwrap();
    fs::write(dir.join("README.md"), b"# proj\n").unwrap();
    fs::write(dir.join(".env"), b"SECRET=1\n").unwrap();
    fs::write(dir.join("筆記 ü.txt"), "中文".as_bytes()).unwrap();
    fs::write(dir.join("src/main.rs"), b"fn main() {}\n").unwrap();
    fs::write(dir.join("src/deep/data.bin"), binary()).unwrap();
    dir
}

#[test]
fn a_folder_comes_as_a_zip_of_what_is_in_it() {
    let (c, cookie) = core();
    let dir = project(&c);
    let r = download(&c, &cookie, &dir);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("content-type"), Some("application/zip"));
    assert_eq!(
        r.header("content-disposition"),
        Some("attachment; filename*=UTF-8''proj.zip")
    );
    assert_eq!(r.header("transfer-encoding"), Some("chunked"));
    assert_eq!(r.header("content-length"), None);
    assert_no_store(&r, "folder");
    let zipped = sorted(unzip(&r.bytes));
    assert!(zipped.iter().any(|(n, _)| n == "empty/"));
    assert_eq!(zipped, on_disk(&dir));
    assert!(unzipped_file(&r.bytes, "_skipped.txt").is_none());
}
