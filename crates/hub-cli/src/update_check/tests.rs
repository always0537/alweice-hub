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
