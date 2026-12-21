//! The transfer engine (PRD-39 C3a) between real cores in this process: A is this machine, and
//! B (and C) are its remote machines, connected straight to their ports. A transfer is written
//! and run as PRD39-S4b's queue will (`run_transfer_for_test`).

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

/// Sets the modification time of `path` to an hour ago, so a copy with the time of now differs.
fn age(path: &Path) {
    let then = SystemTime::now() - Duration::from_secs(3600);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(then)
        .unwrap();
}

/// The files under `dir`, by their path under it, with their SHA-256 and time in seconds.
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

/// A folder of a few files at `at`: one in a subfolder.
fn some_files(at: &Path) {
    fs::create_dir_all(at.join("sub")).unwrap();
    for (name, seed, len) in [("a.txt", 1, 100), ("b.bin", 2, 300_000), ("sub/c", 3, 10)] {
        let p = at.join(name);
        fs::write(&p, bytes(seed, len)).unwrap();
        age(&p);
    }
}

// ---- V14 ----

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
    // Nothing is left half written.
    let parts: Vec<PathBuf> = files_under(&dest)
        .into_iter()
        .filter(|p| p.to_string_lossy().contains(".alweice-part-"))
        .collect();
    assert!(parts.is_empty(), "{parts:?}");
}

// ---- V15 ----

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

// ---- V16 ----

#[test]
fn many_small_files_all_arrive() {
    const FILES: usize = 12_000;
    let a = TestCore::start(&[]);
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    let src = a.home().join("many");
    fs::create_dir_all(&src).unwrap();
    for n in 0..FILES {
        fs::write(src.join(format!("f{n:05}")), n.to_string()).unwrap();
    }
    let dest = b.home().join("in");
    fs::create_dir_all(&dest).unwrap();
    let end = a.run_transfer("copy", "local", vec![s(&src)], "m1", &s(&dest), None);
    assert_eq!(end, "done");
    assert_eq!(fs::read_dir(dest.join("many")).unwrap().count(), FILES);
    assert_eq!(
        fs::read_to_string(dest.join("many").join("f11999")).unwrap(),
        "11999"
    );
}

// ---- V17 ----

#[test]
fn a_transfer_runs_with_no_browser_open() {
    let a = TestCore::start(&[]);
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    assert_eq!(a.browsers(), 0);
    let src = a.home().join("src");
    some_files(&src);
    let dest = b.home().join("in");
    fs::create_dir_all(&dest).unwrap();
    let end = a.run_transfer("copy", "local", vec![s(&src)], "m1", &s(&dest), None);
    assert_eq!(end, "done");
    assert_eq!(tree(&dest.join("src")), tree(&src));
    let row: (String, i64, i64) = a
        .db()
        .query_row("SELECT state, done_files, files FROM transfers", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert_eq!(row, ("done".to_string(), 3, 3));
}

// ---- V18 ----

#[test]
fn between_two_other_machines_it_goes_through_this_one() {
    let a = TestCore::start(&[]);
    let b = TestCore::start(&[]);
    let c = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    connect_to(&a, "m2", &c);
    let src = b.home().join("src");
    some_files(&src);
    fs::write(src.join("big.bin"), bytes(9, 9 * MIB)).unwrap();
    age(&src.join("big.bin"));
    let dest = c.home().join("in");
    fs::create_dir_all(&dest).unwrap();
    let end = a.run_transfer("copy", "m1", vec![s(&src)], "m2", &s(&dest), None);
    assert_eq!(end, "done");
    assert_eq!(tree(&dest.join("src")), tree(&src));
    // B and C know nothing of each other.
    assert!(b.machines().list().is_empty());
    assert!(c.machines().list().is_empty());
}

// ---- V19 ----

#[test]
fn the_item_delay_slows_each_file() {
    let mut a = TestCore::start(&[]);
    let b = TestCore::start(&[]);
    let src = a.home().join("src");
    some_files(&src);
    let dest = b.home().join("in");
    fs::create_dir_all(&dest).unwrap();
    connect_to(&a, "m1", &b);
    let started = Instant::now();
    let end = a.run_transfer("copy", "local", vec![s(&src)], "m1", &s(&dest), None);
    assert_eq!(end, "done");
    let without = started.elapsed();

    a.transfer_item_delay = Some(Duration::from_secs(1));
    a.restart();
    connect_to(&a, "m1", &b);
    let dest = b.home().join("in2");
    fs::create_dir_all(&dest).unwrap();
    let started = Instant::now();
    let end = a.run_transfer("copy", "local", vec![s(&src)], "m1", &s(&dest), None);
    assert_eq!(end, "done");
    let with = started.elapsed();
    assert!(with >= Duration::from_millis(2900), "{with:?}");
    // Compared with the same files sent without it, so a slow machine does not fail it.
    assert!(
        with >= without + Duration::from_millis(2500),
        "{with:?} vs {without:?}"
    );
}

// ---- V21: both sides answer a write the same ----

#[test]
fn a_write_is_answered_the_same_by_this_machine_and_another() {
    let a = TestCore::start(&[]);
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    let id = "01JF0000000000000000000000-1";
    let dest = s(&b.home().join("in").join("f"));
    // A part of 5 bytes, written through A.
    assert_eq!(
        a.transfer_write("m1", id, &dest, 0, 5, b"hello".to_vec()),
        "Ok(())"
    );
    let remote = a.transfer_write("m1", id, &dest, 0, 3, b"abc".to_vec());
    let local = b.transfer_write("local", id, &dest, 0, 3, b"abc".to_vec());
    assert_eq!(local, remote);
    assert!(remote.contains("OFFSET_MISMATCH"), "{remote}");
    assert!(remote.contains("length: Some(5)"), "{remote}");
    // A part that ends up shorter than was to come broke off.
    let short = b.transfer_write("local", id, &dest, 5, 10, b"world".to_vec());
    assert!(short.starts_with("Err(Interrupted("), "{short}");
}
