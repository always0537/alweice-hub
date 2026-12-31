use super::{encode_name, root_name};

#[test]
fn names_keep_only_unreserved_bytes_as_they_are() {
    assert_eq!(encode_name("Report-1_a.b~c.txt"), "Report-1_a.b~c.txt");
    assert_eq!(encode_name("a b"), "a%20b");
    assert_eq!(encode_name("v2#1"), "v2%231");
    assert_eq!(encode_name("100%"), "100%25");
    assert_eq!(
        encode_name("報告 v2#1.md"),
        "%E5%A0%B1%E5%91%8A%20v2%231.md"
    );
    assert_eq!(encode_name("😀.png"), "%F0%9F%98%80.png");
    assert_eq!(encode_name("a'b\"c;d"), "a%27b%22c%3Bd");
}

#[test]
fn a_root_is_named_after_its_drive_or_share() {
    assert_eq!(root_name("/"), "root");
    assert_eq!(root_name("C:\\"), "C");
    assert_eq!(root_name("\\\\nas\\docs\\"), "docs");
}

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{self, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use futures_util::StreamExt;

use super::{
    Disk, Kind, RealDisk, SKIPPED_NAME, Tops, is_loop, unique, write_zip, write_zip_of, zip_stream,
};

type Hook = Arc<dyn Fn() + Send + Sync>;

#[derive(Default, Clone)]
struct FakeDisk {
    gone: Vec<&'static str>,
    breaks_at: HashMap<&'static str, usize>,
    same_as: HashMap<&'static str, PathBuf>,
    on_open: Option<(&'static str, Hook)>,
}

fn named(path: &Path, name: &str) -> bool {
    path.file_name().is_some_and(|n| n == name)
}

impl Disk for FakeDisk {
    fn kind(&self, path: &Path) -> io::Result<Kind> {
        if self.gone.iter().any(|g| named(path, g)) {
            return Err(io::ErrorKind::NotFound.into());
        }
        RealDisk.kind(path)
    }

    fn names(&self, dir: &Path) -> io::Result<Vec<OsString>> {
        RealDisk.names(dir)
    }

    fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
        for (name, real) in &self.same_as {
            if named(path, name) {
                return RealDisk.canonical(real);
            }
        }
        RealDisk.canonical(path)
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn Read>> {
        if let Some((name, hook)) = &self.on_open
            && named(path, name)
        {
            hook();
        }
        let file = RealDisk.open(path)?;
        match self.breaks_at.iter().find(|(name, _)| named(path, name)) {
            Some((_, &at)) => Ok(Box::new(Breaks {
                inner: file,
                left: at,
            })),
            None => Ok(file),
        }
    }
}

struct Breaks {
    inner: Box<dyn Read>,
    left: usize,
}

impl Read for Breaks {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 {
            return Err(io::Error::other("the disk failed"));
        }
        let max = buf.len().min(self.left);
        let n = self.inner.read(&mut buf[..max])?;
        self.left -= n;
        Ok(n)
    }
}

fn noise(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2_654_435_761).max(1);
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 24) as u8
        })
        .collect()
}

fn tree(items: &[(&str, &[u8])]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, bytes) in items {
        let full = dir.path().join(path);
        if path.ends_with('/') {
            std::fs::create_dir_all(&full).unwrap();
        } else {
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(&full, bytes).unwrap();
        }
    }
    dir
}

fn zip_of(disk: &impl Disk, root: &Path) -> Vec<u8> {
    let mut out = Vec::new();
    write_zip(disk, root, &mut out).unwrap();
    out
}

fn entries(zip: &[u8]) -> Vec<(String, Option<Vec<u8>>)> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip)).unwrap();
    (0..archive.len())
        .map(|i| {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            if entry.is_dir() {
                (name, None)
            } else {
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                (name, Some(bytes))
            }
        })
        .collect()
}

fn file_in(zip: &[u8], name: &str) -> Option<Vec<u8>> {
    entries(zip)
        .into_iter()
        .find(|(n, _)| n == name)
        .and_then(|(_, bytes)| bytes)
}

fn skipped(zip: &[u8]) -> String {
    String::from_utf8(file_in(zip, SKIPPED_NAME).unwrap_or_default()).unwrap()
}

#[test]
fn a_folder_is_zipped_by_paths_under_it_in_a_fixed_order() {
    let a = noise(5000, 1);
    let dir = tree(&[
        ("b.txt", b"bee"),
        ("a.bin", &a),
        ("sub/c.md", b"# c"),
        ("empty/", b""),
    ]);
    let zip = zip_of(&RealDisk, dir.path());
    assert_eq!(
        entries(&zip),
        [
            ("a.bin".to_string(), Some(a)),
            ("b.txt".to_string(), Some(b"bee".to_vec())),
            ("empty/".to_string(), None),
            ("sub/".to_string(), None),
            ("sub/c.md".to_string(), Some(b"# c".to_vec())),
        ]
    );
}

#[test]
fn a_file_leaves_before_the_next_ones_are_read() {
    let first = noise(20_000, 7);
    let dir = tree(&[("a.bin", &first), ("b.bin", b"b"), ("c.bin", b"c")]);
    let out = Arc::new(Mutex::new(Vec::new()));
    let writes = Arc::new(Mutex::new(0usize));
    let seen_before_c = Arc::new(Mutex::new(Vec::new()));
    let disk = FakeDisk {
        on_open: Some(("c.bin", {
            let out = out.clone();
            let seen = seen_before_c.clone();
            Arc::new(move || *seen.lock().unwrap() = out.lock().unwrap().clone())
        })),
        ..FakeDisk::default()
    };
    struct Shared(Arc<Mutex<Vec<u8>>>, Arc<Mutex<usize>>);
    impl Write for Shared {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            *self.1.lock().unwrap() += 1;
            self.0.lock().unwrap().extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    write_zip(&disk, dir.path(), Shared(out.clone(), writes.clone())).unwrap();
    let before = seen_before_c.lock().unwrap();
    assert!(before.len() > 19_000, "{} bytes out", before.len());
    assert!(before.starts_with(b"PK\x03\x04"));
    assert!(*writes.lock().unwrap() > 1);
    assert_eq!(file_in(&out.lock().unwrap(), "a.bin"), Some(first));
}

#[test]
fn nothing_skipped_means_no_list() {
    let dir = tree(&[("a.txt", b"a")]);
    let zip = zip_of(&RealDisk, dir.path());
    assert!(file_in(&zip, SKIPPED_NAME).is_none());
}

#[test]
fn what_vanishes_while_walking_is_listed_as_missing() {
    let dir = tree(&[("a.txt", b"a"), ("sub/gone.txt", b"x"), ("sub/z.txt", b"z")]);
    let disk = FakeDisk {
        gone: vec!["gone.txt"],
        ..FakeDisk::default()
    };
    let zip = zip_of(&disk, dir.path());
    assert_eq!(skipped(&zip), "sub/gone.txt \u{2014} missing\n");
    assert_eq!(file_in(&zip, "sub/z.txt"), Some(b"z".to_vec()));
    assert_eq!(file_in(&zip, "a.txt"), Some(b"a".to_vec()));
    let last = entries(&zip).pop().unwrap().0;
    assert_eq!(last, SKIPPED_NAME);
}

#[test]
fn a_folder_that_leads_back_up_is_a_loop() {
    let dir = tree(&[
        ("sub/up/", b""),
        ("sub/twin/", b""),
        ("sub/twin/t.txt", b"t"),
        ("sub/a.txt", b"a"),
        ("other/o.txt", b"o"),
    ]);
    let root = dir.path().to_path_buf();
    let disk = FakeDisk {
        same_as: HashMap::from([("up", root.clone()), ("twin", root.join("other"))]),
        ..FakeDisk::default()
    };
    let zip = zip_of(&disk, &root);
    assert_eq!(skipped(&zip), "sub/up \u{2014} link loop\n");
    assert_eq!(file_in(&zip, "other/o.txt"), Some(b"o".to_vec()));
    assert_eq!(file_in(&zip, "sub/twin/t.txt"), Some(b"t".to_vec()));
    assert_eq!(file_in(&zip, "sub/a.txt"), Some(b"a".to_vec()));
}

#[test]
fn a_loop_is_a_folder_on_the_way_down_or_above_it() {
    let chain = [
        PathBuf::from("/r"),
        PathBuf::from("/r/a"),
        PathBuf::from("/r/a/b"),
    ];
    let chain = || chain.iter().map(PathBuf::as_path);
    assert!(is_loop(chain(), Path::new("/r")));
    assert!(is_loop(chain(), Path::new("/r/a")));
    assert!(is_loop(chain(), Path::new("/")));
    assert!(!is_loop(chain(), Path::new("/r/a/b/c")));
    assert!(!is_loop(chain(), Path::new("/r/x")));
    assert!(!is_loop(chain(), Path::new("/r/ab")));
}

#[test]
fn a_read_error_cuts_the_zip_off_without_its_directory() {
    let dir = tree(&[
        ("a.txt", b"a"),
        ("b.bin", &noise(100_000, 3)),
        ("c.txt", b"c"),
    ]);
    let disk = FakeDisk {
        breaks_at: HashMap::from([("b.bin", 50_000)]),
        ..FakeDisk::default()
    };
    let mut out = Vec::new();
    assert!(write_zip(&disk, dir.path(), &mut out).is_err());
    assert!(out.starts_with(b"PK\x03\x04"));
    assert!(
        !out.windows(4).any(|w| w == b"PK\x01\x02"),
        "central directory written"
    );
    assert!(
        !out.windows(4).any(|w| w == b"PK\x05\x06"),
        "end of directory written"
    );
}

async fn drain(disk: FakeDisk, root: PathBuf) -> (Vec<u8>, bool) {
    let mut stream = std::pin::pin!(zip_stream(disk, root));
    let mut bytes = Vec::new();
    while let Some(piece) = stream.next().await {
        match piece {
            Ok(b) => bytes.extend_from_slice(&b),
            Err(_) => return (bytes, true),
        }
    }
    (bytes, false)
}

#[tokio::test]
async fn the_response_body_fails_when_a_file_fails_midway() {
    let dir = tree(&[("a.txt", b"a"), ("b.bin", &noise(300_000, 5))]);
    let disk = FakeDisk {
        breaks_at: HashMap::from([("b.bin", 200_000)]),
        ..FakeDisk::default()
    };
    let (bytes, failed) = drain(disk, dir.path().to_path_buf()).await;
    assert!(failed);
    assert!(!bytes.windows(4).any(|w| w == b"PK\x01\x02"));
}

#[tokio::test]
async fn the_response_body_ends_cleanly_with_the_whole_zip() {
    let big = noise(300_000, 9);
    let dir = tree(&[("a.txt", b"a"), ("b.bin", &big)]);
    let (bytes, failed) = drain(FakeDisk::default(), dir.path().to_path_buf()).await;
    assert!(!failed);
    assert_eq!(file_in(&bytes, "b.bin"), Some(big));
}

#[test]
fn names_a_zip_already_has_get_a_number() {
    let mut taken = std::collections::HashSet::new();
    assert_eq!(unique(&mut taken, "a.txt".into()), "a.txt");
    assert_eq!(unique(&mut taken, "a.txt".into()), "a (2).txt");
    assert_eq!(unique(&mut taken, "a.txt".into()), "a (3).txt");
    assert_eq!(unique(&mut taken, "d.x/".into()), "d.x/");
    assert_eq!(unique(&mut taken, "d.x/".into()), "d.x (2)/");
    assert_eq!(unique(&mut taken, "d.x/f".into()), "d.x/f");
    assert_eq!(unique(&mut taken, "d.x/f".into()), "d.x/f (2)");
    assert_eq!(unique(&mut taken, ".env".into()), ".env");
    assert_eq!(unique(&mut taken, ".env".into()), ".env (2)");
}

#[test]
fn a_folders_own_skipped_list_stays() {
    let dir = tree(&[(SKIPPED_NAME, b"mine"), ("gone.txt", b"x")]);
    let disk = FakeDisk {
        gone: vec!["gone.txt"],
        ..FakeDisk::default()
    };
    let zip = zip_of(&disk, dir.path());
    assert_eq!(file_in(&zip, SKIPPED_NAME), Some(b"mine".to_vec()));
    assert_eq!(
        file_in(&zip, "_skipped (2).txt"),
        Some("gone.txt \u{2014} missing\n".as_bytes().to_vec())
    );
}

fn zip_of_items(disk: &impl Disk, items: Vec<PathBuf>) -> Vec<u8> {
    let mut out = Vec::new();
    write_zip_of(disk, &Tops::Items(items), &mut out).unwrap();
    out
}

#[test]
fn items_each_sit_at_the_top_under_their_own_name() {
    let dir = tree(&[
        ("shots/a.png", b"a"),
        ("shots/b/c.txt", b"c"),
        ("shots/b/d/", b""),
    ]);
    let shots = dir.path().join("shots");
    let zip = zip_of_items(&RealDisk, vec![shots.join("a.png"), shots.join("b")]);
    let names: Vec<String> = entries(&zip).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["a.png", "b/", "b/c.txt", "b/d/"]);
    assert_eq!(file_in(&zip, "b/c.txt"), Some(b"c".to_vec()));
}

#[test]
fn items_with_one_name_get_numbers() {
    let dir = tree(&[("x/a.txt", b"x"), ("y/a.txt", b"y")]);
    let zip = zip_of_items(
        &RealDisk,
        vec![dir.path().join("x/a.txt"), dir.path().join("y/a.txt")],
    );
    assert_eq!(file_in(&zip, "a.txt"), Some(b"x".to_vec()));
    assert_eq!(file_in(&zip, "a (2).txt"), Some(b"y".to_vec()));
}

#[test]
fn a_missing_item_is_listed_as_skipped() {
    let dir = tree(&[("a.txt", b"a")]);
    let zip = zip_of_items(
        &RealDisk,
        vec![dir.path().join("gone.txt"), dir.path().join("a.txt")],
    );
    assert_eq!(skipped(&zip), "gone.txt \u{2014} missing\n");
    assert_eq!(file_in(&zip, "a.txt"), Some(b"a".to_vec()));
}

#[test]
fn a_folder_item_that_holds_a_way_back_is_a_loop() {
    let dir = tree(&[("top/sub/f.txt", b"f")]);
    let top = dir.path().join("top");
    let disk = FakeDisk {
        same_as: HashMap::from([("sub", top.clone())]),
        ..FakeDisk::default()
    };
    let zip = zip_of_items(&disk, vec![top]);
    assert_eq!(skipped(&zip), "top/sub \u{2014} link loop\n");
}

mod of_the_route {
    use axum::http::HeaderMap;

    use super::super::download;
    use super::*;
    use crate::rig::{Answer, Rig, browser, query, text};

    async fn downloaded(rig: &Rig, path: &Path) -> Answer {
        let query = query(&[("path", &text(path))]);
        Answer::of(download(rig.state(), browser(), HeaderMap::new(), query).await).await
    }

    #[tokio::test]
    async fn a_file_comes_as_it_is_on_disk() {
        let rig = Rig::new();
        let bytes = noise(1024 * 1024 + 4097, 11);
        assert!(bytes.contains(&0) && std::str::from_utf8(&bytes).is_err());
        let r = downloaded(&rig, &rig.file("data.bin", &bytes)).await;
        assert_eq!(r.status, 200);
        assert!(r.bytes == bytes, "the body differs from the file");
        for (name, value) in [
            ("content-length", &*bytes.len().to_string()),
            ("content-type", "application/octet-stream"),
            (
                "content-disposition",
                "attachment; filename*=UTF-8''data.bin",
            ),
        ] {
            assert_eq!(r.header(name), Some(value), "{name}");
        }
    }

    #[cfg(unix)]
    use std::time::{Duration, Instant};

    #[cfg(unix)]
    fn lock(path: &Path) {
        hub_platform::set_unix_mode(path, 0o000).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_fifo_is_not_a_file_and_is_never_opened() {
        let rig = Rig::new();
        let fifo = rig.home().join("pipe");
        crate::tests::mkfifo(&fifo);
        let started = Instant::now();
        let r = downloaded(&rig, &fifo).await;
        assert!(started.elapsed() < Duration::from_secs(5));
        r.assert_error(400, "NOT_A_FILE");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn without_read_permission_a_file_or_folder_is_unreadable() {
        let rig = Rig::new();
        if crate::tests::is_root(&rig.home()) {
            return;
        }
        let (file, folder) = (rig.file("secret.txt", b"secret"), rig.folder("closed"));
        for path in [file, folder] {
            lock(&path);
            let r = downloaded(&rig, &path).await;
            r.assert_error(400, "FILE_UNREADABLE");
        }
    }

    #[cfg(unix)]
    #[test]
    fn what_cannot_be_read_is_left_out_and_listed() {
        let dir = tree(&[
            ("a.txt", b"a"),
            ("sub/secret.txt", b"s"),
            ("sub/z.txt", b"z"),
            ("locked/in.txt", b"i"),
        ]);
        if crate::tests::is_root(dir.path()) {
            return;
        }
        lock(&dir.path().join("sub/secret.txt"));
        lock(&dir.path().join("locked"));
        let zip = zip_of(&RealDisk, dir.path());
        assert_eq!(
            skipped(&zip),
            "locked \u{2014} permission denied\nsub/secret.txt \u{2014} permission denied\n"
        );
        let names: Vec<String> = entries(&zip).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["a.txt", "sub/", "sub/z.txt", SKIPPED_NAME]);
        assert_eq!(file_in(&zip, "a.txt"), Some(b"a".to_vec()));
        assert_eq!(file_in(&zip, "sub/z.txt"), Some(b"z".to_vec()));
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_in_a_folder_is_left_out_without_waiting() {
        let dir = tree(&[("a.txt", b"a")]);
        crate::tests::mkfifo(&dir.path().join("pipe"));
        let started = Instant::now();
        let zip = zip_of(&RealDisk, dir.path());
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(skipped(&zip), "pipe \u{2014} not a regular file\n");
        assert_eq!(file_in(&zip, "a.txt"), Some(b"a".to_vec()));
    }
}
