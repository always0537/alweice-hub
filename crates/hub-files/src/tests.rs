use std::cmp::Ordering;

use super::content::{Kind as FileKind, sniff};
use super::list::{Entry, Kind, natural, order};

fn sorted(names: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = names.iter().map(|s| s.to_string()).collect();
    v.sort_by(|a, b| natural(a, b));
    v
}

#[test]
fn natural_order_ignores_case_and_reads_numbers() {
    assert_eq!(
        sorted(&["file10", "file2", "File1", "a", "B", "file01"]),
        ["a", "B", "File1", "file01", "file2", "file10"]
    );
    assert_eq!(sorted(&["beta", "Alpha"]), ["Alpha", "beta"]);
    assert_eq!(
        sorted(&["v1.10", "v1.9", "v1.9.1", "v1"]),
        ["v1", "v1.9", "v1.9.1", "v1.10"]
    );
    assert_eq!(sorted(&["a.txt", "a1", "a"]), ["a", "a.txt", "a1"]);
}

#[test]
fn equal_names_keep_one_order() {
    assert_eq!(natural("file01", "file1"), Ordering::Less);
    assert_eq!(natural("file1", "file01"), Ordering::Greater);
    assert_eq!(sorted(&["file1", "file01"]), ["file01", "file1"]);
    assert_eq!(sorted(&["a", "A"]), ["A", "a"]);
    assert_eq!(natural("same", "same"), Ordering::Equal);
}

#[test]
fn numbers_longer_than_any_integer_still_compare() {
    let big = "9".repeat(40);
    let bigger = format!("1{}", "0".repeat(40));
    assert_eq!(
        natural(&format!("x{big}"), &format!("x{bigger}")),
        Ordering::Less
    );
    assert_eq!(natural("x007", "x7"), Ordering::Less);
    assert_eq!(natural("x007", "x8"), Ordering::Less);
}

#[test]
fn folders_come_first() {
    let e = |name: &str, kind| Entry {
        name: name.to_string(),
        kind,
        hidden: false,
    };
    let mut v = [
        e("a.txt", Kind::File),
        e("zeta", Kind::Dir),
        e("Alpha", Kind::Dir),
        e("B.md", Kind::File),
    ];
    v.sort_by(order);
    let names: Vec<&str> = v.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["Alpha", "zeta", "a.txt", "B.md"]);
}

#[test]
fn a_probe_never_reads_a_network_path() {
    use std::cell::RefCell;
    use std::path::PathBuf;

    use super::stat::stat_paths;

    let home = tempfile::tempdir().unwrap();
    let local = hub_platform::fs_roots()[0].join("x");
    let paths = [
        "\\\\server\\share\\x".to_string(),
        "//server/share/x".to_string(),
        local.to_string_lossy().into_owned(),
    ];
    let read: RefCell<Vec<PathBuf>> = RefCell::default();
    let fake = |p: &std::path::Path| {
        read.borrow_mut().push(p.to_path_buf());
        Err(std::io::Error::from(std::io::ErrorKind::NotFound))
    };

    let items = stat_paths(&paths, true, home.path(), fake);
    assert!(items.iter().all(|i| i.kind == "missing"), "{items:?}");
    assert_eq!(*read.borrow(), std::slice::from_ref(&local));

    read.borrow_mut().clear();
    let items = stat_paths(&paths, false, home.path(), fake);
    assert_eq!(items.len(), 3);
    let read = read.borrow();
    assert!(read.len() >= 2, "{read:?}");
    assert!(read.iter().any(|p| p.to_string_lossy().contains("server")));
}

#[test]
fn stat_keeps_the_order_and_marks_what_it_cannot_read() {
    use super::stat::stat_paths;

    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("a.txt"), b"abc").unwrap();
    let paths = [
        "relative/x".to_string(),
        "~/a.txt".to_string(),
        "~".to_string(),
        "~/gone".to_string(),
    ];
    let items = stat_paths(&paths, false, home.path(), |p| std::fs::metadata(p));
    let kinds: Vec<&str> = items.iter().map(|i| i.kind).collect();
    assert_eq!(kinds, ["missing", "file", "dir", "missing"]);
    assert_eq!(items[0].path, "relative/x");
    assert_eq!(
        items[1].path,
        hub_platform::normalize_dir("~/a.txt", home.path())
            .unwrap()
            .to_string_lossy()
    );
    assert_eq!(items[1].size, Some(3));
    assert!(items[1].mtime.unwrap() > 0);
    assert_eq!(items[2].size, None);
    assert!(items[2].mtime.is_some());
    assert_eq!((items[3].size, items[3].mtime), (None, None));
}

const TRADITIONAL: &str = "今天天氣很好，我們一起到公園散步。路上看見許多花開了，\
    孩子們在草地上奔跑，老人坐在樹下聊天。這個城市的春天總是來得特別早，\
    街道兩旁的商店也開始擺出新的貨品。";
const SIMPLIFIED: &str = "今天天气很好，我们一起去公园散步。路上看见许多花开了，\
    孩子们在草地上奔跑，老人坐在树下聊天。";

fn encoded(encoding: &'static encoding_rs::Encoding, text: &str) -> Vec<u8> {
    let (bytes, _, unmappable) = encoding.encode(text);
    assert!(!unmappable);
    bytes.into_owned()
}

fn text_in(sample: &[u8]) -> Option<String> {
    match sniff(sample, true) {
        (FileKind::Text, encoding) => encoding,
        (FileKind::Binary, _) => panic!("binary"),
    }
}

#[test]
fn a_byte_order_mark_decides_the_encoding() {
    let mut le = vec![0xFF, 0xFE];
    for unit in "hi\u{0}a".encode_utf16() {
        le.extend(unit.to_le_bytes());
    }
    assert_eq!(text_in(&le).as_deref(), Some("utf-16le"));
    let mut be = vec![0xFE, 0xFF];
    for unit in "hi".encode_utf16() {
        be.extend(unit.to_be_bytes());
    }
    assert_eq!(text_in(&be).as_deref(), Some("utf-16be"));
    let mut utf8 = vec![0xEF, 0xBB, 0xBF];
    utf8.extend("héllo".as_bytes());
    assert_eq!(text_in(&utf8).as_deref(), Some("utf-8"));
}

#[test]
fn legacy_chinese_encodings_are_guessed() {
    let long = TRADITIONAL.repeat(4);
    assert!(long.chars().count() >= 300);
    assert_eq!(
        text_in(&encoded(encoding_rs::BIG5, &long)).as_deref(),
        Some("big5")
    );
    assert_eq!(
        text_in(&encoded(encoding_rs::BIG5, "今天天氣很好")).as_deref(),
        Some("big5")
    );
    assert_eq!(
        text_in(&encoded(encoding_rs::GBK, SIMPLIFIED)).as_deref(),
        Some("gbk")
    );
}

#[test]
fn utf8_ascii_and_empty_are_utf8() {
    assert_eq!(text_in(b"plain ascii\n").as_deref(), Some("utf-8"));
    assert_eq!(text_in(TRADITIONAL.as_bytes()).as_deref(), Some("utf-8"));
    assert_eq!(text_in(b"").as_deref(), Some("utf-8"));
    let cut = &"漢".as_bytes()[..2];
    let mut sample = b"abc".to_vec();
    sample.extend(cut);
    assert_eq!(sniff(&sample, false).1.as_deref(), Some("utf-8"));
}

#[test]
fn a_nul_byte_near_the_start_makes_a_file_binary() {
    assert_eq!(sniff(b"PNG\0\x01\x02", true), (FileKind::Binary, None));
    let mut bom_and_nul = vec![0xEF, 0xBB, 0xBF];
    bom_and_nul.extend(b"a\0b");
    assert_eq!(sniff(&bom_and_nul, true).0, FileKind::Binary);
    let mut late = vec![b'a'; 8 * 1024];
    late.push(0);
    assert_eq!(sniff(&late, true).0, FileKind::Text);
}

#[cfg(unix)]
pub(crate) fn is_root(folder: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(folder).unwrap().uid() == 0
}

#[cfg(unix)]
pub(crate) fn mkfifo(path: &std::path::Path) {
    let made = std::process::Command::new("mkfifo").arg(path).status();
    assert!(made.unwrap().success());
}

pub(crate) fn set_read_only(path: &std::path::Path, read_only: bool) {
    #[cfg(unix)]
    hub_platform::set_unix_mode(path, if read_only { 0o444 } else { 0o644 }).unwrap();
    #[cfg(windows)]
    {
        let mut permissions = std::fs::metadata(path).unwrap().permissions();
        permissions.set_readonly(read_only);
        std::fs::set_permissions(path, permissions).unwrap();
    }
}

#[cfg(windows)]
pub(crate) fn held(path: &std::path::Path, share: u32) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::File::options()
        .read(true)
        .share_mode(share)
        .open(path)
        .unwrap()
}
