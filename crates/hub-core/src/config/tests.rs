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
            update_check: true,
            ..Config::default()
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
            update_check: true,
            ..Config::default()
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
            update_check: false,
            ..Config::default()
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
            update_check: false,
            ..Config::default()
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
        ..Config::default()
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
    assert_eq!(Key::from_name("proxy-origins"), Some(Key::ProxyOrigins));
    assert_eq!(Key::from_name("proxyOrigins"), None);
    assert_eq!(
        Key::ALL,
        [
            Key::Autostart,
            Key::Port,
            Key::UpdateCheck,
            Key::ProxyOrigins
        ]
    );
    assert_eq!(
        Key::ALL.map(Key::name),
        ["autostart", "port", "update-check", "proxy-origins"]
    );
    assert_eq!(Key::UpdateCheck.json_key(), "updateCheck");
    assert_eq!(Key::ProxyOrigins.name(), "proxy-origins");
    assert_eq!(Key::ProxyOrigins.json_key(), "proxyOrigins");
    for key in [Key::Autostart, Key::Port] {
        assert_eq!(key.json_key(), key.name());
    }
}

fn origin(raw: &str) -> ProxyOrigin {
    ProxyOrigin::parse(raw).unwrap_or_else(|e| panic!("{raw}: {e:?}"))
}

#[test]
fn proxy_origins_parse_and_normalize() {
    for (raw, normal) in [
        ("https://mypc.example.ts.net", "https://mypc.example.ts.net"),
        ("http://192.168.1.103:8080", "http://192.168.1.103:8080"),
        (
            "HTTPS://MyPC.Example.ts.net/",
            "https://mypc.example.ts.net",
        ),
        (
            "https://mypc.example.ts.net:443",
            "https://mypc.example.ts.net",
        ),
        ("http://a.lan:80", "http://a.lan"),
        ("https://a.lan:80", "https://a.lan:80"),
        ("http://a.lan:443", "http://a.lan:443"),
        (
            "https://mypc.example.ts.net.",
            "https://mypc.example.ts.net",
        ),
    ] {
        assert_eq!(origin(raw).to_string(), normal, "{raw}");
    }
    let same = [
        "https://mypc.example.ts.net",
        "HTTPS://MyPC.Example.ts.net/",
        "https://mypc.example.ts.net:443",
        "https://mypc.example.ts.net.",
        "Https://MYPC.example.ts.net.:443/",
    ];
    for raw in same {
        assert_eq!(origin(raw), origin(same[0]), "{raw}");
    }
    assert_ne!(origin("https://a.lan"), origin("http://a.lan"));
    assert_ne!(origin("https://a.lan"), origin("https://a.lan:8443"));
}

#[test]
fn proxy_origin_errors() {
    use OriginError::*;
    // Labels of 63 characters joined by `.`, then a short one: 253 and 254 characters in all.
    let label = "a".repeat(63);
    let host253 = format!("{}.{}", [label.as_str(); 3].join("."), "a".repeat(61));
    let host254 = format!("{}.{}", [label.as_str(); 3].join("."), "a".repeat(62));
    assert_eq!(host253.len(), 253);
    assert_eq!(host254.len(), 254);
    let label64 = format!("https://{}.lan", "a".repeat(64));
    let too_long = format!("https://{host254}");
    for (raw, error) in [
        ("mypc.example.ts.net", NoScheme),
        ("ftp://a.lan", BadScheme),
        ("://a.lan", BadScheme),
        ("https://a.lan/x", HasPath),
        ("https://a.lan?x=1", HasPath),
        ("https://a.lan#x", HasPath),
        ("https://a.lan//", HasPath),
        ("https://[fd7a::5]", Ipv6),
        ("https://[fd7a::5]:443", Ipv6),
        ("https://*.ts.net", Wildcard),
        ("https://", BadHost),
        ("https://a_b.lan", BadHost),
        ("https://a..lan", BadHost),
        ("https://user@a.lan", BadHost),
        (label64.as_str(), BadHost),
        (too_long.as_str(), BadHost),
        ("https://a.lan:0", BadPort),
        ("https://a.lan:65536", BadPort),
        ("https://a.lan:x", BadPort),
        ("https://a.lan:", BadPort),
        ("https://a.lan:+80", BadPort),
        ("https://a.lan:99999999999999999999", BadPort),
    ] {
        assert_eq!(ProxyOrigin::parse(raw), Err(error), "{raw}");
    }
    for raw in [
        format!("https://{label}.lan"),
        format!("https://{host253}"),
        "https://a.lan:1".to_string(),
        "https://a.lan:65535".to_string(),
    ] {
        assert!(ProxyOrigin::parse(&raw).is_ok(), "{raw}");
    }
    assert_eq!(origin("https://a.lan:1").to_string(), "https://a.lan:1");
    assert_eq!(
        origin("https://a.lan:65535").to_string(),
        "https://a.lan:65535"
    );
}

#[test]
fn proxy_origin_error_texts() {
    use OriginError::*;
    for (error, raw, text) in [
        (
            NoScheme,
            "mypc.example.ts.net",
            "\"mypc.example.ts.net\" needs http:// or https:// in front, such as https://mypc.example.ts.net.",
        ),
        (
            BadScheme,
            "ftp://a.lan",
            "\"ftp://a.lan\" must start with http:// or https://.",
        ),
        (
            HasPath,
            "https://a.lan/x",
            "\"https://a.lan/x\" must be only the start of the address, without a path, such as https://mypc.example.ts.net.",
        ),
        (
            Ipv6,
            "https://[fd7a::5]",
            "\"https://[fd7a::5]\": IPv6 addresses are not supported; use a host name or an IPv4 address.",
        ),
        (
            Wildcard,
            "https://*.ts.net",
            "\"https://*.ts.net\": wildcards are not supported; add each address.",
        ),
        (
            BadHost,
            "https://a_b.lan",
            "\"https://a_b.lan\" is not a valid address.",
        ),
        (
            BadPort,
            "HTTPS://A.lan:0",
            "\"HTTPS://A.lan:0\" is not a valid address.",
        ),
    ] {
        assert_eq!(error.message(raw), text, "{error:?}");
    }
}

#[test]
fn reads_proxy_origins() {
    let dir = tempfile::tempdir().unwrap();
    assert!(load(dir.path()).unwrap().proxy_origins.is_empty());
    write(dir.path(), r#"{"port": 7811}"#);
    assert!(load(dir.path()).unwrap().proxy_origins.is_empty());
    write(
        dir.path(),
        r#"{"proxyOrigins": ["HTTPS://A.example.ts.net", "http://b.lan:8080"]}"#,
    );
    let read = load(dir.path()).unwrap().proxy_origins;
    assert_eq!(
        read,
        vec![
            origin("https://a.example.ts.net"),
            origin("http://b.lan:8080")
        ]
    );
    // The same address twice (edited by hand) is read as it is.
    write(
        dir.path(),
        r#"{"proxyOrigins": ["https://a.lan", "https://A.lan/"]}"#,
    );
    assert_eq!(load(dir.path()).unwrap().proxy_origins.len(), 2);
}

#[test]
fn broken_proxy_origins_are_invalid() {
    let dir = tempfile::tempdir().unwrap();
    for value in [
        r#""https://a.lan""#,
        "[1]",
        "{}",
        "null",
        r#"["https://a.lan", 2]"#,
    ] {
        write(dir.path(), &format!(r#"{{"proxyOrigins": {value}}}"#));
        assert_eq!(
            invalid_reason(dir.path()),
            "\"proxyOrigins\" must be a list of addresses",
            "{value}"
        );
    }
    write(
        dir.path(),
        r#"{"proxyOrigins": ["https://a.lan", "ftp://b.lan", "https://*.lan"]}"#,
    );
    assert_eq!(
        invalid_reason(dir.path()),
        "\"proxyOrigins\": \"ftp://b.lan\" must start with http:// or https://."
    );
}

#[test]
fn set_proxy_origins_keeps_other_keys() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), r#"{"port": 7811, "future": 1}"#);
    let mut config = load(dir.path()).unwrap();
    config.proxy_origins = vec![
        origin("HTTPS://A.example.ts.net:443/"),
        origin("http://b.lan:8080"),
    ];
    set(dir.path(), Key::ProxyOrigins, &config).unwrap();
    let read = || -> Value {
        serde_json::from_str(&fs::read_to_string(dir.path().join(CONFIG_FILE)).unwrap()).unwrap()
    };
    assert_eq!(
        read(),
        serde_json::json!({
            "port": 7811,
            "future": 1,
            "proxyOrigins": ["https://a.example.ts.net", "http://b.lan:8080"]
        })
    );
    assert_eq!(load(dir.path()).unwrap(), config);
    config.proxy_origins.clear();
    set(dir.path(), Key::ProxyOrigins, &config).unwrap();
    assert_eq!(
        read(),
        serde_json::json!({"port": 7811, "future": 1, "proxyOrigins": []})
    );
}
