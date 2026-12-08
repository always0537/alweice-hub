use super::*;

fn write(dir: &Path, text: &str) {
    fs::write(dir.join(CONFIG_FILE), text).unwrap();
}

fn invalid_reason(dir: &Path) -> String {
    match load(dir).unwrap_err() {
        ConfigError::Invalid(reason) => reason,
        other => panic!("{other}"),
    }
}

#[test]
fn no_file_is_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        load(dir.path()).unwrap(),
        Config {
            autostart: false,
            port: 7800,
            update_check: true
        }
    );
    write(dir.path(), "{}");
    assert_eq!(load(dir.path()).unwrap(), Config::default());
}

#[test]
fn reads_both_keys() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        r#"{"autostart": true, "port": 7811, "later": [1]}"#,
    );
    assert_eq!(
        load(dir.path()).unwrap(),
        Config {
            autostart: true,
            port: 7811,
            update_check: true
        }
    );
}

#[test]
fn a_missing_update_check_is_on() {
    let dir = tempfile::tempdir().unwrap();
    assert!(load(dir.path()).unwrap().update_check);
    write(dir.path(), r#"{"autostart": true, "port": 7811}"#);
    assert!(load(dir.path()).unwrap().update_check);
}

#[test]
fn reads_update_check() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), r#"{"updateCheck": false}"#);
    assert_eq!(
        load(dir.path()).unwrap(),
        Config {
            autostart: false,
            port: 7800,
            update_check: false
        }
    );
    write(
        dir.path(),
        r#"{"autostart": true, "port": 7811, "updateCheck": false}"#,
    );
    assert_eq!(
        load(dir.path()).unwrap(),
        Config {
            autostart: true,
            port: 7811,
            update_check: false
        }
    );
    write(dir.path(), r#"{"updateCheck": true}"#);
    assert!(load(dir.path()).unwrap().update_check);
}

#[test]
fn broken_files_are_invalid() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "{not json");
    assert!(invalid_reason(dir.path()).contains("key must be a string"));
    write(dir.path(), "[1, 2]");
    assert_eq!(invalid_reason(dir.path()), "it is not a JSON object");
    write(dir.path(), r#"{"autostart": "yes"}"#);
    assert_eq!(
        invalid_reason(dir.path()),
        "\"autostart\" must be true or false"
    );
    write(dir.path(), r#"{"updateCheck": "off"}"#);
    assert_eq!(
        invalid_reason(dir.path()),
        "\"updateCheck\" must be true or false"
    );
    for port in ["0", "65536", "-1", "\"7800\"", "78.5"] {
        write(dir.path(), &format!(r#"{{"port": {port}}}"#));
        assert_eq!(
            invalid_reason(dir.path()),
            "\"port\" must be a number from 1 to 65535",
            "{port}"
        );
    }
    write(dir.path(), r#"{"port": 65535}"#);
    assert_eq!(load(dir.path()).unwrap().port, 65535);
    write(dir.path(), r#"{"port": 1}"#);
    assert_eq!(load(dir.path()).unwrap().port, 1);
}

#[test]
fn the_message_names_the_file() {
    assert_eq!(
        ConfigError::Invalid("x".into()).to_string(),
        "config.json is not valid: x"
    );
}

#[test]
fn set_keeps_other_keys() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        r#"{"autostart": true, "port": 7800, "theme": {"dark": true}}"#,
    );
    let mut config = load(dir.path()).unwrap();
    config.port = 7811;
    set(dir.path(), Key::Port, &config).unwrap();
    let value: Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join(CONFIG_FILE)).unwrap()).unwrap();
    assert_eq!(
        value,
        serde_json::json!({"autostart": true, "port": 7811, "theme": {"dark": true}})
    );
    let leftovers: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|n| n.to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn set_update_check_uses_its_json_key() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        r#"{"autostart": true, "port": 7811, "theme": {"dark": true}}"#,
    );
    let mut config = load(dir.path()).unwrap();
    config.update_check = false;
    set(dir.path(), Key::UpdateCheck, &config).unwrap();
    let value: Value =
        serde_json::from_str(&fs::read_to_string(dir.path().join(CONFIG_FILE)).unwrap()).unwrap();
    let object = value.as_object().unwrap();
    assert_eq!(object.get("updateCheck"), Some(&Value::Bool(false)));
    assert!(!object.contains_key("update-check"), "{value}");
    assert_eq!(
        value,
        serde_json::json!({
            "autostart": true,
            "port": 7811,
            "theme": {"dark": true},
            "updateCheck": false
        })
    );
    assert!(!load(dir.path()).unwrap().update_check);
}

#[test]
fn set_writes_only_its_key_into_a_new_file() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("data");
    let config = Config {
        autostart: true,
        port: 9,
        update_check: false,
    };
    set(&sub, Key::Autostart, &config).unwrap();
    let value: Value =
        serde_json::from_str(&fs::read_to_string(sub.join(CONFIG_FILE)).unwrap()).unwrap();
    assert_eq!(value, serde_json::json!({"autostart": true}));
}

#[test]
fn set_does_not_overwrite_a_broken_file() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), r#"{"port": 0, "x": 1}"#);
    let err = set(dir.path(), Key::Autostart, &Config::default()).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid(_)), "{err}");
    assert_eq!(
        fs::read_to_string(dir.path().join(CONFIG_FILE)).unwrap(),
        r#"{"port": 0, "x": 1}"#
    );
}

#[test]
fn key_names() {
    assert_eq!(Key::from_name("autostart"), Some(Key::Autostart));
    assert_eq!(Key::from_name("port"), Some(Key::Port));
    assert_eq!(Key::from_name("Port"), None);
    assert_eq!(Key::from_name("update-check"), Some(Key::UpdateCheck));
    assert_eq!(Key::from_name("updateCheck"), None);
    assert_eq!(
        Key::ALL.map(Key::name),
        ["autostart", "port", "update-check"]
    );
    assert_eq!(Key::UpdateCheck.json_key(), "updateCheck");
    for key in [Key::Autostart, Key::Port] {
        assert_eq!(key.json_key(), key.name());
    }
}
