use super::*;

fn v(s: &str) -> Version {
    Version::parse(s).unwrap()
}

#[test]
fn read_latest_cases() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(read_latest(dir.path()), None, "no file");
    for (text, want) in [
        ("not json", None),
        ("[]", None),
        ("{}", None),
        (r#"{"latest":1}"#, None),
        (r#"{"latest":"v0.4.0"}"#, None),
        (r#"{"latest":"0.4"}"#, None),
        (r#"{"latest":"0.4.0"}"#, Some("0.4.0")),
    ] {
        std::fs::write(dir.path().join(UPDATE_FILE), text).unwrap();
        assert_eq!(
            read_latest(dir.path()).map(|v| v.to_string()).as_deref(),
            want,
            "{text}"
        );
    }
}

#[test]
fn new_version_cases() {
    for (check, latest, installed, want) in [
        (true, Some("0.4.0"), Some("0.3.0"), Some("0.4.0")),
        (true, Some("0.10.0"), Some("0.9.0"), Some("0.10.0")),
        (true, Some("0.4.0"), Some("0.4.0"), None),
        (true, Some("0.3.0"), Some("0.4.0"), None),
        (false, Some("0.4.0"), Some("0.3.0"), None),
        (true, None, Some("0.3.0"), None),
        (true, Some("0.4.0"), None, None),
        (true, Some("0.4.0"), Some("garbage"), None),
    ] {
        assert_eq!(
            new_version(check, latest.map(v), installed).map(|v| v.to_string()),
            want.map(str::to_string),
            "{check} {latest:?} {installed:?}"
        );
    }
}

#[test]
fn the_check_loop_waits_then_every_six_hours() {
    assert_eq!(DEFAULT_FIRST_DELAY, Duration::from_secs(30));
    assert_eq!(CHECK_EVERY, Duration::from_secs(6 * 60 * 60));
    let first = Duration::from_secs(7);
    let mut waits = Vec::new();
    let mut checks = 0;
    check_loop(
        first,
        CHECK_EVERY,
        |d| {
            waits.push(d);
            waits.len() < 4
        },
        || checks += 1,
    );
    assert_eq!(waits, [first, CHECK_EVERY, CHECK_EVERY, CHECK_EVERY]);
    assert_eq!(checks, 3);
}

#[test]
fn check_delay_text_cases() {
    for (text, want) in [
        ("1", Some(1)),
        (" 1\n", Some(1)),
        ("0", Some(0)),
        ("", None),
        ("x", None),
        ("-1", None),
        ("1.5", None),
    ] {
        assert_eq!(
            check_delay_text(text),
            want.map(Duration::from_secs),
            "{text:?}"
        );
    }
}

#[test]
fn write_then_read() {
    let dir = tempfile::tempdir().unwrap();
    write_latest(dir.path(), &v("0.3.5")).unwrap();
    write_latest(dir.path(), &v("0.4.0")).unwrap();
    let text = std::fs::read_to_string(dir.path().join(UPDATE_FILE)).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value, serde_json::json!({ "latest": "0.4.0" }));
    assert_eq!(read_latest(dir.path()), Some(v("0.4.0")));
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, [UPDATE_FILE]);
}

#[test]
fn known_latest_cases() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(known_latest(true, dir.path()), None, "no update.json");
    std::fs::write(dir.path().join(UPDATE_FILE), r#"{"latest":"0.9.0"}"#).unwrap();
    assert_eq!(known_latest(true, dir.path()), Some("0.9.0".to_string()));
    assert_eq!(known_latest(false, dir.path()), None, "the check is off");
}

#[test]
fn is_newer_cases() {
    assert!(is_newer("0.10.0", "0.9.9"));
    assert!(!is_newer("0.9.9", "0.10.0"));
    assert!(!is_newer("0.9.0", "0.9.0"));
    assert!(!is_newer("v1", "0.1.0"));
    assert!(!is_newer("0.1.0", "v1"));
}

#[test]
fn no_address_to_ask_when_the_check_is_off() {
    let url = Some("https://a.example/latest.json".to_string());
    assert_eq!(address(true, url.clone()), url);
    assert_eq!(address(false, url), None);
    assert_eq!(address(true, None), None);
}
