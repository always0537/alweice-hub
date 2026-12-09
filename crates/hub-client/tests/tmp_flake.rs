//! TEMPORARY (do not merge): which downloads from `FakeRelease` end with "Peer disconnected"
//! on Windows CI. Same bytes under different names and sizes, many times, each through a new
//! server, like `update` does (a small file first, then the asset).

#![cfg(feature = "test-hooks")]

use std::collections::BTreeMap;

use hub_client::release::download_from;
use hub_client::testing::fake_release::FakeRelease;

#[test]
#[ignore]
fn tmp_which_downloads_fail() {
    let names = [
        "alweice-hub-x86_64-pc-windows-msvc.exe",
        "a.exe",
        "a.bin",
        "alweice-web.tar.gz",
    ];
    let sizes = [5usize, 2 * 1024 * 1024];
    let rounds = 150;
    let mut fails: BTreeMap<String, usize> = BTreeMap::new();
    let mut errors: BTreeMap<String, usize> = BTreeMap::new();
    let dir = tempfile::tempdir().unwrap();
    for round in 0..rounds {
        for name in names {
            for size in sizes {
                let server = FakeRelease::start();
                let body = vec![b'x'; size];
                server.put("0.0.2", "SHA256SUMS", b"small first");
                server.put("0.0.2", name, &body);
                let first = dir.path().join(format!("sums-{round}"));
                let _ = download_from(&server.base(), "0.0.2", "SHA256SUMS", &first);
                let to = dir.path().join(format!("{round}-{size}-{name}"));
                let key = format!("{name} {size}B");
                *fails.entry(key.clone()).or_default() += 0;
                if let Err(e) = download_from(&server.base(), "0.0.2", name, &to) {
                    *fails.entry(key.clone()).or_default() += 1;
                    let msg = e.to_string();
                    let msg = msg
                        .split(&server.base())
                        .collect::<Vec<_>>()
                        .join("<base>");
                    *errors.entry(msg).or_default() += 1;
                }
                let _ = std::fs::remove_file(&to);
            }
        }
    }
    println!("TMP_RESULT rounds={rounds}");
    for (k, v) in &fails {
        println!("TMP_RESULT fail {k}: {v}/{rounds}");
    }
    for (k, v) in &errors {
        println!("TMP_RESULT error x{v}: {k}");
    }
}
