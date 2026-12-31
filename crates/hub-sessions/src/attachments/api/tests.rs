use std::fs;
use std::time::{Duration, SystemTime};

use hub_base::testing::{Resp, files_under};

use super::*;
use crate::testing::alone::Alone;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";
const PNG_ID: &str = "f02a830cf03a1cf756c0461481db682bc9254a5a399f847494d33850c3ff7156.png";

async fn upload(alone: &Alone, content: &[u8]) -> Resp {
    let mark = ("x-alweice-upload", "1");
    alone
        .send("PUT", UPLOAD_PATH, &[mark], content.to_vec())
        .await
}

fn assert_kept(answer: &Resp) {
    assert_eq!(answer.status, 200, "{}", answer.body);
}

#[tokio::test]
async fn the_same_picture_is_kept_once_and_starts_its_30_days_again() {
    let alone = Alone::start().await;
    let dir = alone.data().join(DIR);
    let path = dir.join(PNG_ID);
    let answer = upload(&alone, PNG).await;
    assert_kept(&answer);
    assert_eq!(answer.json(), json!({"id": PNG_ID}));
    let long_ago = SystemTime::now() - Duration::from_secs(20 * 86_400);
    let file = fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(long_ago).unwrap();
    drop(file);

    let answer = upload(&alone, PNG).await;
    assert_kept(&answer);
    assert_eq!(answer.json(), json!({"id": PNG_ID}));
    assert_eq!(files_under(&dir), std::slice::from_ref(&path));
    assert_eq!(fs::read(&path).unwrap(), PNG);
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    let age = modified.elapsed().unwrap_or_default();
    assert!(age < Duration::from_secs(60), "{age:?}");
}

#[tokio::test]
async fn what_is_refused_is_not_kept() {
    let alone = Alone::start().await;
    let mut big = PNG.to_vec();
    big.resize(3_750_001, 0);
    let r = upload(&alone, &big).await;
    assert_eq!((r.status, r.code()), (413, "PAYLOAD_TOO_LARGE".to_string()));
    for content in [
        &b""[..],
        b"<svg xmlns='http://www.w3.org/2000/svg'/>",
        b"RIFF1234WAVE",
    ] {
        let answer = upload(&alone, content).await;
        assert_eq!(
            (answer.status, answer.code()),
            (400, "NOT_A_PICTURE".to_string())
        );
        assert_eq!(
            answer.json()["error"]["message"],
            "This is not a PNG, JPEG, GIF or WebP picture."
        );
    }
    let without_mark = alone.ask("PUT", UPLOAD_PATH, PNG).await;
    assert_eq!(
        (without_mark.status, without_mark.code()),
        (400, "BAD_REQUEST".to_string())
    );
    assert!(files_under(&alone.data().join(DIR)).is_empty());

    big.truncate(3_750_000);
    assert_kept(&upload(&alone, &big).await);
}
