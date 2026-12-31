#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::machines::connect_to;
use common::{JSON, TestCore, files_under, sign_in};
use serde_json::json;
use sha2::{Digest, Sha256};

const MIB: usize = 1024 * 1024;

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn sha(path: &Path) -> String {
    Sha256::digest(fs::read(path).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn secs(path: &Path) -> u64 {
    fs::symlink_metadata(path)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn bytes(seed: u8, len: usize) -> Vec<u8> {
    (0..len)
        .map(|n| (n as u8).wrapping_mul(13).wrapping_add(seed))
        .collect()
}

fn age(path: &Path) {
    let then = SystemTime::now() - Duration::from_secs(3600);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(then)
        .unwrap();
}

fn tree(dir: &Path) -> Vec<(String, String, u64)> {
    let mut found: Vec<(String, String, u64)> = files_under(dir)
        .into_iter()
        .filter(|p| p.is_file())
        .map(|p| {
            let rel = p
                .strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            (rel, sha(&p), secs(&p))
        })
        .collect();
    found.sort();
    found
}

fn some_files(at: &Path) {
    fs::create_dir_all(at.join("sub")).unwrap();
    for (name, seed, len) in [("a.txt", 1, 100), ("b.bin", 2, 300_000), ("sub/c", 3, 10)] {
        let p = at.join(name);
        fs::write(&p, bytes(seed, len)).unwrap();
        age(&p);
    }
}

#[test]
fn files_go_from_this_machine_to_another() {
    let a = TestCore::start(&[]);
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    let src = a.home().join("src");
    fs::create_dir_all(src.join("empty")).unwrap();
    fs::write(src.join("small.bin"), bytes(1, MIB + 1)).unwrap();
    fs::write(src.join("big.bin"), bytes(2, 9 * MIB)).unwrap();
    for f in ["small.bin", "big.bin"] {
        age(&src.join(f));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let run = src.join("run.sh");
        fs::write(&run, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&run, fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink("/nonexistent/x", src.join("l")).unwrap();
    }
    let dest = b.home().join("in");
    fs::create_dir_all(&dest).unwrap();
    let end = a.run_transfer("copy", "local", vec![s(&src)], "m1", &s(&dest), None);
    assert_eq!(end, "done");
    let got = dest.join("src");
    assert_eq!(tree(&got), tree(&src));
    assert!(got.join("empty").is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode(&got.join("run.sh")), 0o755);
        assert_eq!(
            fs::read_link(got.join("l")).unwrap(),
            PathBuf::from("/nonexistent/x")
        );
    }
    let parts: Vec<PathBuf> = files_under(&dest)
        .into_iter()
        .filter(|p| p.to_string_lossy().contains(".alweice-part-"))
        .collect();
    assert!(parts.is_empty(), "{parts:?}");
}

#[test]
fn a_move_from_another_machine_leaves_the_originals_in_its_trash() {
    let a = TestCore::start(&[]);
    let b = TestCore::start(&[]);
    b.set_password(common::live::PASSWORD);
    let cookie = sign_in(&b);
    connect_to(&a, "m1", &b);
    let src = b.home().join("src");
    some_files(&src);
    let before = tree(&src);
    let dest = a.home().join("in");
    fs::create_dir_all(&dest).unwrap();
    let end = a.run_transfer("move", "m1", vec![s(&src)], "local", &s(&dest), None);
    assert_eq!(end, "done");
    assert_eq!(tree(&dest.join("src")), before);
    assert!(!src.exists());

    let r = b.req("GET", "/api/files/trash", &[("Cookie", &cookie)], None);
    assert_eq!(r.status, 200, "{}", r.body);
    let items = r.json()["items"].as_array().unwrap().clone();
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["name"], json!("src"));
    let id = items[0]["id"].as_str().unwrap().to_string();
    let r = b.req(
        "POST",
        "/api/files/trash/restore",
        &[("Cookie", &cookie), JSON],
        Some(&json!({ "ids": [id] }).to_string()),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !src.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(tree(&src), before);
}
