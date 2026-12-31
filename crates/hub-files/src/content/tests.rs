use super::*;
use crate::rig::{Answer, Rig, browser, query, text};

async fn read(rig: &Rig, path: &std::path::Path, more: &[(&str, &str)]) -> Answer {
    let path = text(path);
    let query = query(&[&[("path", path.as_str())], more].concat());
    Answer::of(content(rig.state(), browser(), HeaderMap::new(), query).await).await
}

async fn read_raw(rig: &Rig, path: &std::path::Path) -> Answer {
    let query = query(&[("path", &text(path))]);
    Answer::of(raw(rig.state(), browser(), HeaderMap::new(), query).await).await
}

#[tokio::test]
async fn a_big_file_comes_in_pieces_of_1_mib() {
    const MIB: usize = 1024 * 1024;
    let rig = Rig::new();
    let bytes: Vec<u8> = (0..3 * MIB).map(|i| (i % 251) as u8).collect();
    let path = rig.file("big.bin", &bytes);
    let mut joined = Vec::new();
    let pieces: [&[(&str, &str)]; 3] = [
        &[],
        &[("offset", "1048576"), ("length", "5000000")],
        &[("offset", "2097152")],
    ];
    for (i, more) in pieces.into_iter().enumerate() {
        let r = read(&rig, &path, more).await;
        assert_eq!((r.status, r.bytes.len()), (200, MIB), "{more:?}");
        assert_eq!(r.header("x-file-size"), Some(&*(3 * MIB).to_string()));
        if i > 0 {
            assert_eq!(r.header("x-file-kind"), None, "{more:?}");
            assert_eq!(r.header("x-file-encoding"), None, "{more:?}");
        }
        joined.extend(r.bytes);
    }
    assert!(joined == bytes);
    let r = read(&rig, &path, &[("offset", "10"), ("length", "5")]).await;
    assert_eq!(r.bytes, &bytes[10..15]);
    for past in ["3145728", "9999999"] {
        let r = read(&rig, &path, &[("offset", past)]).await;
        assert_eq!((r.status, r.bytes.len()), (200, 0), "{past}");
    }
}

#[tokio::test]
async fn raw_is_typed_by_its_extension() {
    let rig = Rig::new();
    for (name, expected) in [
        ("a.png", "image/png"),
        ("a.svg", "image/svg+xml"),
        ("a.html", "text/html"),
        ("a.unknownext", "application/octet-stream"),
    ] {
        let r = read_raw(&rig, &rig.file(name, b"x")).await;
        assert_eq!(r.status, 200, "{name}");
        assert_eq!(r.header("content-type"), Some(expected), "{name}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn what_is_not_a_readable_regular_file_is_refused_without_waiting() {
    use std::time::{Duration, Instant};
    let rig = Rig::new();
    let fifo = rig.home().join("pipe");
    crate::tests::mkfifo(&fifo);
    let closed = rig.file("closed.txt", b"secret");
    hub_platform::set_unix_mode(&closed, 0o000).unwrap();
    for (path, code) in [
        (fifo.as_path(), "NOT_A_FILE"),
        (std::path::Path::new("/dev/null"), "NOT_A_FILE"),
        (closed.as_path(), "FILE_UNREADABLE"),
    ] {
        let started = Instant::now();
        read(&rig, path, &[]).await.assert_error(400, code);
        read_raw(&rig, path).await.assert_error(400, code);
        assert!(started.elapsed() < Duration::from_secs(5), "{path:?}");
    }
}
