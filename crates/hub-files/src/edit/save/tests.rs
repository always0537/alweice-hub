use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::body::Bytes;
use hub_base::BaseHooks;
use serde_json::{Value, json};

use super::*;
use crate::rig::{
    Answer, Rig, browser, link, mtime_of, names_in, stalled_after, text, upload_headers,
};
use crate::tests::set_read_only;
use crate::write::hash;

fn check(text: &str) -> Value {
    let Check { length, sum } = Check::of(text);
    json!({"length": length, "sum": sum})
}

fn ascii_edit(path: &Path, old: &str, from: usize, to: usize, insert: &str) -> Value {
    json!({
        "path": text(path),
        "base": hash(old.as_bytes()),
        "encoding": "utf-8",
        "eol": "lf",
        "changes": [{"from": from, "to": to, "insert": insert}],
        "check": check(&format!("{}{insert}{}", &old[..from], &old[to..])),
    })
}

fn new_file(path: &Path, content: &str) -> Value {
    json!({
        "path": text(path),
        "base": null,
        "encoding": "utf-8",
        "bom": false,
        "eol": "lf",
        "changes": [{"from": 0, "to": 0, "insert": content}],
        "check": check(content),
    })
}

fn with(mut body: Value, more: Value) -> Value {
    for (key, value) in more.as_object().unwrap() {
        body[key] = value.clone();
    }
    body
}

async fn saved(rig: &Rig, body: &Value) -> Result<Saved, ApiError> {
    save_in_turn(&rig.state, body.to_string().into()).await
}

async fn refused(rig: &Rig, body: &Value) -> (u16, &'static str) {
    let e = saved(rig, body).await.unwrap_err();
    (e.status.as_u16(), e.code)
}

async fn assert_saves(rig: &Rig, body: &Value, path: &Path, want: &[u8]) {
    let saved = saved(rig, body).await.unwrap();
    assert!(fs::read(path).unwrap() == want);
    let told = (saved.hash, saved.size, saved.mtime);
    assert_eq!(told, (hash(want), want.len(), mtime_of(path)));
}

fn assert_alone(path: &Path) {
    let name = path.file_name().unwrap().to_str().unwrap();
    assert_eq!(names_in(path.parent().unwrap()), [name]);
}

#[tokio::test]
async fn a_result_that_does_not_match_is_not_written() {
    let rig = Rig::new();
    let path = rig.file("work/a.txt", b"the old words");
    let good = ascii_edit(&path, "the old words", 4, 7, "new");
    let sum = good["check"]["sum"].clone();
    let whole = with(
        good.clone(),
        json!({"full": true, "changes": [{"from": 0, "to": 13, "insert": "the new words"}]}),
    );
    let mut refusals = 0;
    for body in [&good, &whole] {
        for wrong in [
            json!({"length": 12, "sum": sum}),
            json!({"length": 13, "sum": 1}),
        ] {
            let body = with(body.clone(), json!({ "check": wrong }));
            assert_eq!(refused(&rig, &body).await, (409, "CHECK_FAILED"));
            refusals += 1;
            let told = rig.log().matches("nothing was written").count();
            assert_eq!(told, refusals);
        }
    }
    assert_eq!(fs::read(&path).unwrap(), b"the old words");
    assert_alone(&path);
    let log = rig.log();
    assert!(log.contains("a.txt"), "{log}");
    assert!(!log.contains("words") && !log.contains("new"), "{log}");
}

#[tokio::test]
async fn the_whole_text_can_be_sent() {
    let rig = Rig::new();
    let old = "\u{feff}a\r\nb\r\n";
    let path = rig.file("a.txt", old.as_bytes());
    let text = "c\n\u{4e2d}\n";
    let body = with(
        new_file(&path, text),
        json!({
            "base": hash(old.as_bytes()),
            "eol": "crlf",
            "full": true,
            "changes": [{"from": 0, "to": 4, "insert": text}],
        }),
    );
    let want = "\u{feff}c\r\n\u{4e2d}\r\n".as_bytes();
    assert_saves(&rig, &body, &path, want).await;

    for changes in [
        json!([]),
        json!([{"from": 0, "to": 1, "insert": "x"}, {"from": 1, "to": 2, "insert": "y"}]),
    ] {
        let body = with(
            body.clone(),
            json!({"base": hash(want), "changes": changes}),
        );
        assert_eq!(refused(&rig, &body).await, (400, "BAD_REQUEST"));
    }
    assert_eq!(fs::read(&path).unwrap(), want);
}

fn deleted(rig: &Rig) -> (PathBuf, Value) {
    let path = rig.at("work/deep/a.txt");
    let body = with(
        new_file(&path, "a\n中\n"),
        json!({"encoding": "utf-16le", "bom": true, "eol": "crlf"}),
    );
    (path, body)
}

#[tokio::test]
async fn a_deleted_file_is_saved_again() {
    let rig = Rig::new();
    let (path, body) = deleted(&rig);
    let want: Vec<u8> = "\u{feff}a\r\n中\r\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert_saves(&rig, &body, &path, &want).await;
    assert_alone(&path);
    let mode = |path: &Path| hub_platform::unix_mode(&fs::metadata(path).unwrap());
    let plain = path.with_file_name("plain.txt");
    fs::write(&plain, b"x").unwrap();
    assert_eq!(mode(&path), mode(&plain));
}

#[tokio::test]
async fn a_new_file_needs_its_whole_text_as_one_change() {
    let rig = Rig::new();
    let (_, body) = deleted(&rig);
    for changes in [
        json!([]),
        json!([{"from": 0, "to": 1, "insert": "a"}]),
        json!([{"from": 0, "to": 0, "insert": "a"}, {"from": 0, "to": 0, "insert": "b"}]),
    ] {
        let body = with(body.clone(), json!({ "changes": changes }));
        assert_eq!(refused(&rig, &body).await, (400, "BAD_REQUEST"));
    }
    assert!(!rig.home().join("work").exists());
}

#[tokio::test]
async fn a_new_file_is_not_made_inside_a_file() {
    let rig = Rig::new();
    let path = rig.file("a.txt", b"text");
    let inside = path.join("sub").join("b.txt");
    assert_eq!(
        refused(&rig, &new_file(&inside, "b")).await,
        (500, "FAILED")
    );
    assert_eq!(fs::read(&path).unwrap(), b"text");
}

#[tokio::test]
async fn a_new_file_goes_where_its_link_leads() {
    let rig = Rig::new();
    let at = rig.home().join("link.txt");
    let missing = rig.at("gone/c.txt");
    if !link(&missing, &at) {
        return;
    }
    assert_saves(&rig, &new_file(&at, "c"), &missing, b"c").await;
    assert!(fs::symlink_metadata(&at).unwrap().is_symlink());
}

#[tokio::test]
async fn a_missing_file_is_not_made_by_itself() {
    let rig = Rig::new();
    let path = rig.file("work/a.txt", b"text");
    fs::remove_file(&path).unwrap();
    let body = ascii_edit(&path, "text", 0, 0, "x");
    assert_eq!(refused(&rig, &body).await, (404, "ITEM_GONE"));
    assert!(names_in(path.parent().unwrap()).is_empty());
}

#[tokio::test]
async fn a_read_only_file_is_not_written() {
    let rig = Rig::new();
    #[cfg(unix)]
    if crate::tests::is_root(&rig.home()) {
        return;
    }
    let path = rig.file("work/a.txt", b"text");
    set_read_only(&path, true);
    let refused = refused(&rig, &ascii_edit(&path, "text", 0, 0, "x")).await;
    set_read_only(&path, false);
    assert_eq!(refused, (400, "PERMISSION_DENIED"));
    assert_eq!(fs::read(&path).unwrap(), b"text");
    assert_alone(&path);
}

#[cfg(windows)]
#[tokio::test]
async fn a_file_another_program_holds_is_in_use() {
    const FILE_SHARE_READ: u32 = 1;
    let rig = Rig::new();
    let path = rig.file("work/a.txt", b"text");
    for share in [0, FILE_SHARE_READ] {
        let held = crate::tests::held(&path, share);
        let refused = refused(&rig, &ascii_edit(&path, "text", 0, 0, "x")).await;
        drop(held);
        assert_eq!(refused, (409, "IN_USE"), "{share}");
        assert_eq!(fs::read(&path).unwrap(), b"text");
    }
    assert_alone(&path);
}

#[tokio::test]
async fn a_link_stays_a_link() {
    let rig = Rig::new();
    let path = rig.file("work/a.txt", b"text");
    let at = rig.home().join("link.txt");
    let target = Path::new("work").join("a.txt");
    if !link(&target, &at) {
        return;
    }
    assert_saves(&rig, &ascii_edit(&at, "text", 0, 4, "new"), &path, b"new").await;
    assert_eq!(fs::read_link(&at).unwrap(), target);
    assert_alone(&path);
}

#[tokio::test]
async fn a_save_may_hold_more_than_other_requests() {
    let rig = Rig::new();
    let path = rig.file("a.txt", b"text");
    let big = "b".repeat(1024 * 1024);
    let body = ascii_edit(&path, "text", 4, 4, &big).to_string();
    let headers = upload_headers(body.len());
    let answer = save(rig.state(), browser(), headers, body.into()).await;
    assert_eq!(Answer::of(answer).await.json()["size"], 4 + big.len());
    assert!(fs::read(&path).unwrap() == format!("text{big}").as_bytes());
}

#[tokio::test]
async fn a_save_over_64_mib_is_refused() {
    const MIB: usize = 1024 * 1024;
    let rig = Rig::new();
    let piece = Bytes::from(vec![b' '; MIB]);
    let pieces = (0..64).map(move |_| piece.clone());
    let pieces = pieces.chain([Bytes::from_static(b" ")]);
    let body = Body::from_stream(futures_util::stream::iter(
        pieces.map(Ok::<_, std::io::Error>),
    ));
    let answer = save(rig.state(), browser(), upload_headers(64 * MIB + 1), body).await;
    Answer::of(answer)
        .await
        .assert_error(413, "PAYLOAD_TOO_LARGE");
}

#[tokio::test(start_paused = true)]
async fn a_save_that_stops_half_way_writes_nothing() {
    let idle = Duration::from_secs(1);
    let rig = Rig::with_hooks(BaseHooks {
        upload_idle: Some(idle),
        ..BaseHooks::default()
    });
    let path = rig.file("a.txt", b"text");
    let body = ascii_edit(&path, "text", 0, 0, "x").to_string();
    let half = body[..body.len() / 2].to_string();
    let start = tokio::time::Instant::now();
    let answer = save(
        rig.state(),
        browser(),
        upload_headers(body.len()),
        stalled_after(half),
    );
    Answer::of(answer.await).await.assert_error(400, "FAILED");
    assert_eq!(start.elapsed(), idle);
    assert_eq!(fs::read(&path).unwrap(), b"text");
}

#[tokio::test]
async fn old_leftovers_of_the_same_file_go() {
    let rig = Rig::new();
    let path = rig.file("work/a.txt", b"text");
    let now = std::time::SystemTime::now();
    let left = |name: String, hours: u64| {
        let at = rig.file(&format!("work/{name}"), b"left");
        let opened = fs::File::options().write(true).open(at).unwrap();
        let then = now - Duration::from_secs(hours * 60 * 60);
        opened.set_modified(then).unwrap();
        name
    };
    let id = |n: u8| format!("{n:032x}");
    left(format!(".a.txt.alweice-edit-{}", id(1)), 2);
    let mut want = vec![
        "a.txt".to_string(),
        left(format!(".a.txt.alweice-edit-{}", id(2)), 0),
        left(format!(".b.txt.alweice-edit-{}", id(3)), 2),
        left(format!("a.txt.alweice-backup-{}", id(4)), 24 * 365),
    ];
    want.sort();
    assert_saves(&rig, &ascii_edit(&path, "text", 0, 0, "x"), &path, b"xtext").await;
    assert_eq!(names_in(path.parent().unwrap()), want);
}

#[tokio::test]
async fn a_file_with_the_longest_name_is_saved() {
    let rig = Rig::new();
    for name in ["a".repeat(255), "中".repeat(85)] {
        let path = rig.file(&format!("work/{name}"), b"text");
        assert_saves(&rig, &ascii_edit(&path, "text", 0, 0, "x"), &path, b"xtext").await;
        let other = rig.home().join("other");
        fs::hard_link(&path, &other).unwrap();
        assert_saves(&rig, &ascii_edit(&path, "xtext", 0, 1, ""), &path, b"text").await;
        fs::remove_file(&other).unwrap();
        fs::remove_file(&path).unwrap();
        assert_saves(&rig, &new_file(&path, "again"), &path, b"again").await;
        assert_alone(&path);
        fs::remove_file(&path).unwrap();
    }
}
