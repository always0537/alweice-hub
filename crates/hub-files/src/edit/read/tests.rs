use serde_json::Value;

use super::*;
use crate::rig::{Answer, Rig, browser, mtime_of, query, text};
use crate::tests::set_read_only;

const BIG5_TEXT: &str = "這是一個測試檔案，內容是中文。\n這是一個測試檔案，內容是中文。\n";

async fn read_ok(rig: &Rig, path: &Path, more: &[(&str, &str)]) -> Value {
    let path = text(path);
    let query = query(&[&[("path", path.as_str())], more].concat());
    let answer = read(rig.state(), browser(), HeaderMap::new(), query).await;
    Answer::of(answer).await.json()
}

#[tokio::test]
async fn a_file_is_read_to_edit() {
    let rig = Rig::new();
    let (big5, _, lost) = encoding_rs::BIG5.encode(BIG5_TEXT);
    assert!(!lost);
    let mut crlf = Vec::new();
    for byte in big5.iter() {
        if *byte == b'\n' {
            crlf.push(b'\r');
        }
        crlf.push(*byte);
    }
    let utf16: Vec<u8> = "\u{feff}a中\r\nb\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let cases: [(&str, &[u8], Value); 4] = [
        (
            "utf8.txt",
            "a\n中\n".as_bytes(),
            json!({"encoding": "utf-8", "bom": false, "eol": "lf", "text": "a\n中\n"}),
        ),
        (
            "big5.txt",
            &crlf,
            json!({"encoding": "big5", "bom": false, "eol": "crlf", "text": BIG5_TEXT}),
        ),
        (
            "utf16.txt",
            &utf16,
            json!({"encoding": "utf-16le", "bom": true, "eol": "lf", "text": "a中\nb\n"}),
        ),
        (
            "empty.txt",
            b"",
            json!({"encoding": "utf-8", "bom": false, "eol": "lf", "text": ""}),
        ),
    ];
    for (name, bytes, mut want) in cases {
        let path = rig.file(&format!("work/{name}"), bytes);
        let asked = rig.home().join("work").join("..").join("work").join(name);
        want["path"] = json!(rig.normalized(&path));
        want["hash"] = json!(hash(bytes));
        want["size"] = json!(bytes.len());
        want["mtime"] = json!(mtime_of(&path));
        want["readable"] = json!(true);
        want["writable"] = json!(true);
        want["lock"] = json!(null);
        assert_eq!(read_ok(&rig, &asked, &[]).await, want, "{name}");
    }
}

#[tokio::test]
async fn known_content_is_not_sent_again() {
    let rig = Rig::new();
    let path = rig.file("a.txt", b"text\n");
    let known = hash(b"text\n");
    let same = json!({
        "same": true,
        "hash": known,
        "size": 5,
        "mtime": mtime_of(&path),
        "writable": true,
        "lock": null,
    });
    assert_eq!(read_ok(&rig, &path, &[("known", &known)]).await, same);
    let sent = read_ok(&rig, &path, &[("known", &hash(b"other"))]).await;
    assert_eq!(sent["text"], "text\n");
    assert_eq!(sent.get("same"), None);
}

#[test]
fn a_file_already_being_edited_may_be_bigger() {
    const MIB: u64 = 1024 * 1024;
    assert_eq!(limit_for(None).unwrap(), 10 * MIB);
    assert_eq!(limit_for(Some("1")).unwrap(), 64 * MIB);
    assert_eq!(limit_for(Some("2")).unwrap_err().code, "BAD_REQUEST");
}

#[tokio::test]
async fn a_file_over_the_limit_is_too_big() {
    let rig = Rig::new();
    let path = rig.file("a.txt", b"12345");
    let whole = open(&rig.state, path.clone(), 5).await.unwrap();
    let read = Answer::of(answer(whole, None, None).unwrap()).await.json();
    assert_eq!((&read["size"], &read["text"]), (&json!(5), &json!("12345")));

    let e = open(&rig.state, path.clone(), 4).await.err().unwrap();
    assert_eq!((e.status.as_u16(), e.code), (400, "TOO_BIG"));

    let grown = open(&rig.state, path.clone(), 5).await.unwrap();
    fs::write(&path, b"123456").unwrap();
    assert_eq!(answer(grown, None, None).unwrap_err().code, "TOO_BIG");
}

#[tokio::test]
async fn each_way_of_opening_has_its_limit() {
    let rig = Rig::new();
    let path = rig.file("a.txt", b"");
    let code = async |len: u64, more: &[(&str, &str)]| {
        let file = File::options().write(true).open(&path).unwrap();
        file.set_len(len).unwrap();
        let path = text(&path);
        let query = query(&[&[("path", path.as_str())], more].concat());
        let auth = browser();
        let read = run(&rig.state, auth.as_deref(), &HeaderMap::new(), query).await;
        read.unwrap_err().code
    };
    assert_eq!(code(MAX_OPEN + 1, &[]).await, "TOO_BIG");
    assert_eq!(code(MAX_OPEN + 1, &[("editing", "1")]).await, "NOT_TEXT");
    assert_eq!(code(MAX_EDITED + 1, &[("editing", "1")]).await, "TOO_BIG");
}

#[test]
fn asking_whether_it_can_be_written_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    fs::write(&path, b"text").unwrap();
    let before = mtime_of(&path);
    assert!(is_writable(&path));
    assert_eq!(mtime_of(&path), before);
    assert_eq!(fs::read(&path).unwrap(), b"text");
}

#[cfg(windows)]
#[test]
fn a_file_another_program_holds_counts_as_writable() {
    const FILE_SHARE_READ: u32 = 1;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    fs::write(&path, b"text").unwrap();
    let held = crate::tests::held(&path, FILE_SHARE_READ);
    assert!(File::options().write(true).open(&path).is_err());
    assert!(is_writable(&path));
    drop(held);
}

#[test]
fn a_read_only_file_is_not_writable() {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    if crate::tests::is_root(dir.path()) {
        return;
    }
    let path = dir.path().join("a.txt");
    fs::write(&path, b"text").unwrap();
    set_read_only(&path, true);
    let writable = is_writable(&path);
    set_read_only(&path, false);
    assert!(!writable);
}
