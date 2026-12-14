use super::*;

fn written(result: &UpdateResult) -> Value {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    write(&path, result).unwrap();
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, vec![FILE.to_string()], "no temporary file is left");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.ends_with('\n') && text.trim_end().lines().count() == 1,
        "{text}"
    );
    serde_json::from_str(&text).unwrap()
}

#[test]
fn writes_each_shape() {
    assert_eq!(
        written(&UpdateResult::Running {
            pid: 4321,
            started_at: 1_765_700_000_123
        }),
        json!({"status":"running","pid":4321,"startedAt":1_765_700_000_123_u64})
    );
    assert_eq!(
        written(&UpdateResult::Done {
            from: Some("0.8.0".into()),
            to: "0.9.0".into()
        }),
        json!({"status":"done","from":"0.8.0","to":"0.9.0"})
    );
    assert_eq!(
        written(&UpdateResult::Done {
            from: None,
            to: "0.9.0".into()
        }),
        json!({"status":"done","from":null,"to":"0.9.0"})
    );
    assert_eq!(
        written(&UpdateResult::UpToDate {
            version: "0.9.0".into()
        }),
        json!({"status":"up_to_date","version":"0.9.0"})
    );
    assert_eq!(
        written(&UpdateResult::Failed(Failed {
            step: Some("download".into()),
            message: "Update failed at download: x. Log: /d/logs/core.log".into(),
            log: Some("/d/logs/core.log".into()),
            kept: Some("0.8.0".into()),
            rollback_failed: false,
        })),
        json!({"status":"failed","step":"download",
               "message":"Update failed at download: x. Log: /d/logs/core.log",
               "log":"/d/logs/core.log","kept":"0.8.0","rollbackFailed":false})
    );
    assert_eq!(
        written(&UpdateResult::Failed(Failed::plain(
            "Could not check for a new version: x"
        ))),
        json!({"status":"failed","step":null,"message":"Could not check for a new version: x",
               "log":null,"kept":null,"rollbackFailed":false})
    );
}

#[test]
fn status_comes_first() {
    assert_eq!(
        UpdateResult::Failed(Failed::plain("Unreadable update result.")).to_line(),
        r#"{"status":"failed","step":null,"message":"Unreadable update result.","log":null,"kept":null,"rollbackFailed":false}"#
    );
    assert_eq!(
        UpdateResult::Running {
            pid: 7,
            started_at: 8
        }
        .to_line(),
        r#"{"status":"running","pid":7,"startedAt":8}"#
    );
}

#[test]
fn a_write_replaces_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    write(
        &path,
        &UpdateResult::Running {
            pid: 1,
            started_at: 2,
        },
    )
    .unwrap();
    let done = UpdateResult::UpToDate {
        version: "1.0.0".into(),
    };
    write(&path, &done).unwrap();
    assert_eq!(read(&path), Found::Ended(done));
}

#[test]
fn a_write_into_a_missing_folder_fails_and_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missing").join(FILE);
    assert!(
        write(
            &path,
            &UpdateResult::Running {
                pid: 1,
                started_at: 2
            }
        )
        .is_err()
    );
    assert!(!dir.path().join("missing").exists());
}

#[test]
fn reads_each_kind() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    assert_eq!(read(&path), Found::Missing);
    for text in [
        "not json",
        "",
        "[]",
        "{}",
        r#"{"pid":1,"startedAt":2}"#,
        r#"{"status":"walking"}"#,
        r#"{"status":"running","pid":1}"#,
        r#"{"status":"running","pid":-1,"startedAt":2}"#,
        r#"{"status":"done","to":"1.0.0"}"#,
        r#"{"status":"failed","step":null,"message":"m","log":null,"kept":null}"#,
        r#"{"status":"failed","step":3,"message":"m","log":null,"kept":null,"rollbackFailed":false}"#,
    ] {
        std::fs::write(&path, text).unwrap();
        assert_eq!(read(&path), Found::Unreadable, "{text}");
    }
    std::fs::write(
        &path,
        r#"{"status":"running","pid":4321,"startedAt":1765700000123}"#,
    )
    .unwrap();
    assert_eq!(
        read(&path),
        Found::Running {
            pid: 4321,
            started_at: 1_765_700_000_123
        }
    );
    std::fs::write(&path, r#"{"status":"done","from":null,"to":"0.9.0"}"#).unwrap();
    assert_eq!(
        read(&path),
        Found::Ended(UpdateResult::Done {
            from: None,
            to: "0.9.0".into()
        })
    );
    std::fs::write(&path, r#"{"status":"up_to_date","version":"0.9.0"}"#).unwrap();
    assert_eq!(
        read(&path),
        Found::Ended(UpdateResult::UpToDate {
            version: "0.9.0".into()
        })
    );
    std::fs::write(
        &path,
        r#"{"status":"failed","step":"verify","message":"a\nb","log":"/l","kept":null,"rollbackFailed":true}"#,
    )
    .unwrap();
    assert_eq!(
        read(&path),
        Found::Ended(UpdateResult::Failed(Failed {
            step: Some("verify".into()),
            message: "a\nb".into(),
            log: Some("/l".into()),
            kept: None,
            rollback_failed: true,
        }))
    );
}

#[test]
fn reads_back_what_it_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    for result in [
        UpdateResult::Done {
            from: Some("0.1.0".into()),
            to: "0.2.0".into(),
        },
        UpdateResult::Failed(Failed::plain("x")),
    ] {
        write(&path, &result).unwrap();
        assert_eq!(read(&path), Found::Ended(result));
    }
}

/// `judge` over the given reads, in order, with `same_process` always answering `alive`.
fn judged(reads: Vec<Found>, alive: bool) -> (Option<UpdateResult>, usize) {
    let mut reads = reads.into_iter();
    let mut count = 0;
    let result = judge(
        || {
            count += 1;
            reads.next().expect("read once too often")
        },
        |_, _| alive,
    );
    (result, count)
}

fn running() -> Found {
    Found::Running {
        pid: 4321,
        started_at: 1_765_700_000_123,
    }
}

#[test]
fn judge_cases() {
    let done = UpdateResult::Done {
        from: Some("0.8.0".into()),
        to: "0.9.0".into(),
    };
    assert_eq!(judged(vec![Found::Missing], false), (None, 1));
    assert_eq!(
        judged(vec![Found::Unreadable], false),
        (Some(UpdateResult::Failed(Failed::plain(UNREADABLE))), 1)
    );
    assert_eq!(
        judged(vec![Found::Ended(done.clone())], false),
        (Some(done.clone()), 1)
    );
    assert_eq!(
        judged(vec![running()], true),
        (
            Some(UpdateResult::Running {
                pid: 4321,
                started_at: 1_765_700_000_123
            }),
            1
        )
    );
    assert_eq!(
        judged(vec![running(), running()], false),
        (
            Some(UpdateResult::Failed(Failed::plain(ENDED_WITHOUT_RESULT))),
            2
        )
    );
    assert_eq!(
        judged(vec![running(), Found::Ended(done.clone())], false),
        (Some(done), 2),
        "the result written just after the first read"
    );
}

#[test]
fn a_new_live_update_on_the_second_read_is_running() {
    let mut reads = vec![
        running(),
        Found::Running {
            pid: 99,
            started_at: 5,
        },
    ]
    .into_iter();
    let result = judge(|| reads.next().unwrap(), |pid, _| pid == 99);
    assert_eq!(
        result,
        Some(UpdateResult::Running {
            pid: 99,
            started_at: 5
        })
    );
}

#[test]
fn background_ended_cases() {
    let busy = hub_client::install_lock::BUSY;
    assert_eq!(background_ended(true, ""), Ok(()));
    assert_eq!(
        background_ended(false, &format!("{busy}\n")),
        Err(NotStarted::Busy(busy.to_string()))
    );
    assert_eq!(
        background_ended(false, "The update did not start.\r\n"),
        Err(NotStarted::Other("The update did not start.".to_string()))
    );
}
