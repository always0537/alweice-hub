use super::*;
use hub_platform::{FakePlatform, Platform};
use std::fs;

fn ctx(p: &FakePlatform, dir: &Path) -> Ctx<'static> {
    let p: &'static FakePlatform = Box::leak(Box::new(p.clone()));
    Ctx {
        platform: p,
        data_dir: dir.to_path_buf(),
        names: autostart::names(),
        no_systemd: false,
    }
}

fn two_origins() -> Vec<core_config::ProxyOrigin> {
    ["https://a.example.ts.net", "http://b.lan:8080"]
        .map(|raw| core_config::ProxyOrigin::parse(raw).unwrap())
        .to_vec()
}

#[test]
fn list_is_sorted_name_equals_value() {
    assert_eq!(
        list_text(&Config::default()),
        "autostart=off\nport=7800\nproxy-origins=\nupdate-check=on\n"
    );
    let c = Config {
        autostart: true,
        port: 7811,
        update_check: false,
        ..Config::default()
    };
    assert_eq!(
        list_text(&c),
        "autostart=on\nport=7811\nproxy-origins=\nupdate-check=off\n"
    );
    let c = Config {
        proxy_origins: two_origins(),
        ..Config::default()
    };
    assert_eq!(
        list_text(&c),
        "autostart=off\nport=7800\nproxy-origins=https://a.example.ts.net,http://b.lan:8080\nupdate-check=on\n"
    );
}

#[test]
fn get_prints_one_origin_per_line() {
    let mut c = Config::default();
    assert_eq!(get_text(&c, Key::ProxyOrigins), "");
    assert_eq!(get_text(&c, Key::Port), "7800\n");
    assert_eq!(get_text(&c, Key::Autostart), "off\n");
    c.proxy_origins = two_origins();
    assert_eq!(
        get_text(&c, Key::ProxyOrigins),
        "https://a.example.ts.net\nhttp://b.lan:8080\n"
    );
}

#[test]
fn set_proxy_origins_points_to_add() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    let message = "Use alweice-hub config add proxy-origins <origin> or config remove proxy-origins <origin>.";
    assert_eq!(
        set(&c, "proxy-origins", "https://a.lan").unwrap_err(),
        message
    );
    assert!(!dir.path().join("config.json").exists());
    let text = r#"{"port": 7811, "proxyOrigins": ["https://b.lan"]}"#;
    fs::write(dir.path().join("config.json"), text).unwrap();
    assert_eq!(
        set(&c, "proxy-origins", "https://a.lan").unwrap_err(),
        message
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("config.json")).unwrap(),
        text
    );
}

#[test]
fn values_are_checked() {
    assert!(parse_value(Key::Autostart, "on").unwrap().autostart);
    assert!(!parse_value(Key::Autostart, "off").unwrap().autostart);
    for bad in ["On", "true", "1", ""] {
        assert_eq!(
            parse_value(Key::Autostart, bad).unwrap_err(),
            "autostart must be on or off."
        );
    }
    assert_eq!(parse_value(Key::Port, "1").unwrap().port, 1);
    assert_eq!(parse_value(Key::Port, "65535").unwrap().port, 65535);
    for bad in ["0", "65536", "-1", "x", "", "7800.0"] {
        assert_eq!(
            parse_value(Key::Port, bad).unwrap_err(),
            "port must be 1-65535.",
            "{bad}"
        );
    }
    assert!(parse_value(Key::UpdateCheck, "on").unwrap().update_check);
    assert!(!parse_value(Key::UpdateCheck, "off").unwrap().update_check);
    assert_eq!(
        parse_value(Key::UpdateCheck, "yes").unwrap_err(),
        "update-check must be on or off."
    );
}

#[test]
fn unknown_names_list_the_settings() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    assert_eq!(
        set(&c, "colour", "red").unwrap_err(),
        "Unknown setting colour. Settings: autostart, port, update-check, proxy-origins."
    );
    assert_eq!(
        key("colour").unwrap_err(),
        "Unknown setting colour. Settings: autostart, port, update-check, proxy-origins."
    );
    assert!(!dir.path().join("config.json").exists());
}

#[test]
fn set_port_only_saves() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    assert_eq!(
        set(&c, "port", "7811").unwrap(),
        vec!["Saved. Run alweice-hub restart to use it."]
    );
    assert_eq!(load(dir.path()).unwrap().port, 7811);
    assert!(p.state().spawned.is_empty());
}

#[test]
fn autostart_on_registers_first_and_saves_after() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    // Not installed: refused, nothing saved.
    assert!(
        set(&c, "autostart", "on")
            .unwrap_err()
            .starts_with("Install Alweice Hub first: ")
    );
    assert!(!dir.path().join("config.json").exists());

    let exe = crate::paths::installed_exe(dir.path());
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::write(&exe, b"").unwrap();
    p.state().linger_allowed = false;
    let lines = set(&c, "autostart", "on").unwrap();
    assert_eq!(lines[0], "Alweice Hub will start at login.");
    assert!(
        lines[1].contains("sudo loginctl enable-linger tester"),
        "{lines:?}"
    );
    assert!(load(dir.path()).unwrap().autostart);
    assert!(p.user_unit_enabled(&c.names.service));

    assert_eq!(
        set(&c, "autostart", "off").unwrap(),
        vec!["Alweice Hub will not start at login."]
    );
    assert!(!load(dir.path()).unwrap().autostart);
    assert!(!p.user_unit_enabled(&c.names.service));
}

#[test]
fn autostart_off_without_systemd_only_saves() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    p.state().user_services = false;
    let c = ctx(&p, dir.path());
    set(&c, "autostart", "off").unwrap();
    assert!(!load(dir.path()).unwrap().autostart);
    assert!(dir.path().join("config.json").exists());
}

#[test]
fn a_broken_file_is_reported_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("config.json"), "{oops").unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    let err = set(&c, "port", "7811").unwrap_err();
    assert!(err.starts_with("config.json is not valid: "), "{err}");
    assert!(
        load(dir.path())
            .unwrap_err()
            .starts_with("config.json is not valid: ")
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("config.json")).unwrap(),
        "{oops"
    );
}

#[test]
fn login_start_is_put_back_when_the_setting_cannot_be_saved() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, dir.path());
    let exe = crate::paths::installed_exe(dir.path());
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::write(&exe, b"").unwrap();
    // A folder where config.json's temporary file goes: the write fails.
    let blocker = dir
        .path()
        .join(format!("config.json.{}.tmp", std::process::id()));
    fs::create_dir(&blocker).unwrap();
    let err = set(&c, "autostart", "on").unwrap_err();
    assert!(err.starts_with("Cannot write "), "{err}");
    assert!(!p.user_unit_enabled(&c.names.service), "left on");

    // And the other way round.
    fs::remove_dir(&blocker).unwrap();
    set(&c, "autostart", "on").unwrap();
    fs::create_dir(&blocker).unwrap();
    assert!(set(&c, "autostart", "off").is_err());
    assert!(p.user_unit_enabled(&c.names.service), "left off");
}

#[test]
fn add_and_remove_proxy_origins() {
    let dir = tempfile::tempdir().unwrap();
    // The data folder does not exist yet: `add` makes it.
    let data = dir.path().join("data");
    let p = FakePlatform::new(dir.path());
    let c = ctx(&p, &data);
    let file = data.join("config.json");
    let saved = "Saved. Run alweice-hub restart to use it.";
    let on_file = || -> serde_json::Value {
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap()
    };

    // Names first: nothing is made or read.
    for (name, message) in [
        (
            "autostart",
            "Only proxy-origins has a list of values; use alweice-hub config set <name> <value>.",
        ),
        (
            "port",
            "Only proxy-origins has a list of values; use alweice-hub config set <name> <value>.",
        ),
        (
            "update-check",
            "Only proxy-origins has a list of values; use alweice-hub config set <name> <value>.",
        ),
        (
            "colour",
            "Unknown setting colour. Settings: autostart, port, update-check, proxy-origins.",
        ),
    ] {
        for add in [true, false] {
            assert_eq!(
                change_list(&c, name, "x", add).unwrap_err(),
                message,
                "{name}"
            );
        }
    }
    assert!(!data.exists());

    assert_eq!(
        change_list(&c, "proxy-origins", "HTTPS://MyPC.example.ts.net/", true).unwrap(),
        vec!["Added https://mypc.example.ts.net.", saved]
    );
    assert_eq!(
        on_file(),
        serde_json::json!({"proxyOrigins": ["https://mypc.example.ts.net"]})
    );
    // Other keys stay.
    set(&c, "port", "7811").unwrap();
    assert_eq!(
        change_list(&c, "proxy-origins", "http://b.lan:8080", true).unwrap(),
        vec!["Added http://b.lan:8080.", saved]
    );
    assert_eq!(
        on_file(),
        serde_json::json!({
            "proxyOrigins": ["https://mypc.example.ts.net", "http://b.lan:8080"],
            "port": 7811
        })
    );

    // Failures change nothing.
    let before = fs::read(&file).unwrap();
    for (raw, add, message) in [
        (
            "mypc.example.ts.net",
            true,
            "\"mypc.example.ts.net\" needs http:// or https:// in front, such as https://mypc.example.ts.net.",
        ),
        (
            "ftp://a.lan",
            true,
            "\"ftp://a.lan\" must start with http:// or https://.",
        ),
        (
            "https://a.lan/x",
            true,
            "\"https://a.lan/x\" must be only the start of the address, without a path, such as https://mypc.example.ts.net.",
        ),
        (
            "https://[fd7a::5]",
            true,
            "\"https://[fd7a::5]\": IPv6 addresses are not supported; use a host name or an IPv4 address.",
        ),
        (
            "https://*.ts.net",
            true,
            "\"https://*.ts.net\": wildcards are not supported; add each address.",
        ),
        (
            "https://a_b.lan",
            true,
            "\"https://a_b.lan\" is not a valid address.",
        ),
        (
            "https://MyPC.example.ts.net:443",
            true,
            "https://mypc.example.ts.net is already in proxy-origins.",
        ),
        (
            "https://c.lan",
            false,
            "https://c.lan is not in proxy-origins.",
        ),
        (
            "ftp://a.lan",
            false,
            "\"ftp://a.lan\" must start with http:// or https://.",
        ),
    ] {
        assert_eq!(
            change_list(&c, "proxy-origins", raw, add).unwrap_err(),
            message,
            "{raw}"
        );
        assert_eq!(fs::read(&file).unwrap(), before, "{raw}");
    }

    assert_eq!(
        change_list(&c, "proxy-origins", "https://MYPC.example.ts.net", false).unwrap(),
        vec!["Removed https://mypc.example.ts.net.", saved]
    );
    assert_eq!(
        on_file()["proxyOrigins"],
        serde_json::json!(["http://b.lan:8080"])
    );

    // The same address twice (edited by hand): one remove takes both.
    fs::write(
        &file,
        r#"{"proxyOrigins": ["https://a.lan", "http://b.lan:8080", "https://A.lan:443"]}"#,
    )
    .unwrap();
    assert_eq!(
        change_list(&c, "proxy-origins", "https://a.lan", true).unwrap_err(),
        "https://a.lan is already in proxy-origins."
    );
    change_list(&c, "proxy-origins", "https://a.lan", false).unwrap();
    assert_eq!(
        on_file()["proxyOrigins"],
        serde_json::json!(["http://b.lan:8080"])
    );

    // A broken file is reported and kept.
    fs::write(&file, r#"{"port": 0}"#).unwrap();
    for add in [true, false] {
        assert_eq!(
            change_list(&c, "proxy-origins", "https://a.lan", add).unwrap_err(),
            "config.json is not valid: \"port\" must be a number from 1 to 65535"
        );
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), r#"{"port": 0}"#);
}
