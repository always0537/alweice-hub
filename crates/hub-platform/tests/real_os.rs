//! Tests that change real OS settings: a Run value (Windows), a systemd user unit and linger
//! (Linux). They are `#[ignore]` and do nothing unless `HUB_TEST_REAL_OS=1`; CI runs them with
//! `cargo test ... -- --ignored`. Every name is a random test name, never the product's, and
//! everything is removed afterwards.

use std::time::{SystemTime, UNIX_EPOCH};

fn real_os() -> bool {
    std::env::var("HUB_TEST_REAL_OS").as_deref() == Ok("1")
}

fn suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    format!("{}-{nanos}", std::process::id())
}

#[cfg(windows)]
#[test]
#[ignore]
fn run_value_round_trip() {
    if !real_os() {
        return;
    }
    let p = hub_platform::native();
    let name = format!("AlweiceHubTest-{}", suffix());
    let command = r#""C:\Program Files\x\hub.exe" serve --data-dir "C:\d""#;
    assert_eq!(p.run_value_get(&name).unwrap(), None);
    p.run_value_set(&name, command).unwrap();
    let read = p.run_value_get(&name).unwrap();
    let disabled = p.run_value_disabled_in_task_manager(&name);
    p.run_value_remove(&name).unwrap();
    assert_eq!(read.as_deref(), Some(command));
    assert!(!disabled);
    assert_eq!(p.run_value_get(&name).unwrap(), None);
    // Removing what is not there is fine.
    p.run_value_remove(&name).unwrap();
}

#[cfg(unix)]
#[test]
#[ignore]
fn user_unit_round_trip() {
    if !real_os() {
        return;
    }
    let p = hub_platform::native();
    assert!(p.user_services_available(), "no systemd user manager");
    let name = format!("alweice-hub-test-{}", suffix());
    let unit = "[Unit]\nDescription=Alweice Hub test\n\n[Service]\nExecStart=/bin/sleep 300\n\n[Install]\nWantedBy=default.target\n";
    let result = (|| -> std::io::Result<()> {
        assert!(!p.user_unit_exists(&name));
        p.write_user_unit(&name, unit)?;
        assert!(p.user_unit_exists(&name));
        assert!(!p.user_unit_enabled(&name));
        p.enable_user_unit(&name)?;
        assert!(p.user_unit_enabled(&name));
        p.start_user_unit(&name)?;
        p.stop_user_unit_no_block(&name)?;
        p.disable_user_unit(&name)?;
        assert!(!p.user_unit_enabled(&name));
        Ok(())
    })();
    let _ = p.disable_user_unit(&name);
    let home = p.home_dir().unwrap();
    let dir = match std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        Some(base) => std::path::PathBuf::from(base),
        None => home.join(".config"),
    };
    let _ = std::fs::remove_file(dir.join("systemd/user").join(format!("{name}.service")));
    result.unwrap();
}

#[cfg(unix)]
#[test]
#[ignore]
fn linger_for_the_current_user() {
    if !real_os() {
        return;
    }
    let p = hub_platform::native();
    let user = p.current_user_name().unwrap();
    // The CI runner's user already has linger; turning it on again must succeed and change
    // nothing. Never turned off here: the runner depends on it.
    p.enable_linger_no_ask(&user).unwrap();
    assert!(p.linger_enabled(&user));
}

/// The user's PATH under a test value name: added once, removed alone, the rest and the value's
/// type kept.
#[cfg(windows)]
#[test]
#[ignore]
fn user_path_in_a_test_value() {
    use hub_platform::testing::{env_value, remove_env_value, set_env_value};
    use std::path::Path;

    if !real_os() {
        return;
    }
    struct Cleanup(String);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = remove_env_value(&self.0);
        }
    }
    let p = hub_platform::native();
    let name = format!("AlweiceHubTestPath-{}", suffix());
    let _cleanup = Cleanup(name.clone());
    let names = hub_platform::OsNames {
        path_value: name.clone(),
        home: std::path::PathBuf::from(r"C:\nowhere"),
    };
    let data = Path::new(r"C:\Users\x\.alweice-test");
    let bin = data.join("bin");

    // A value that does not exist is created as REG_EXPAND_SZ.
    assert!(!p.user_path_contains(&bin, data, &names));
    assert!(p.user_path_add(&bin, data, &names).unwrap());
    assert_eq!(
        env_value(&name).unwrap(),
        Some((bin.display().to_string(), true))
    );
    p.user_path_remove(&bin, data, &names).unwrap();
    assert_eq!(env_value(&name).unwrap(), None, "an empty value is removed");

    // An existing REG_EXPAND_SZ with other entries.
    let before = r"%USERPROFILE%\tools;C:\Other";
    set_env_value(&name, before, true).unwrap();
    assert!(p.user_path_add(&bin, data, &names).unwrap());
    assert!(!p.user_path_add(&bin, data, &names).unwrap());
    let (text, expand) = env_value(&name).unwrap().unwrap();
    assert_eq!(text, format!("{before};{}", bin.display()));
    assert!(expand);
    assert_eq!(text.matches(&*bin.display().to_string()).count(), 1);
    assert!(p.user_path_contains(&bin, data, &names));
    // The same folder spelled differently counts as there.
    let upper = std::path::PathBuf::from(format!("{}\\", bin.display()).to_uppercase());
    assert!(!p.user_path_add(&upper, data, &names).unwrap());

    p.user_path_remove(&bin, data, &names).unwrap();
    assert_eq!(env_value(&name).unwrap(), Some((before.to_string(), true)));
    assert!(!p.user_path_contains(&bin, data, &names));

    // A REG_SZ stays REG_SZ.
    set_env_value(&name, r"C:\A", false).unwrap();
    p.user_path_add(&bin, data, &names).unwrap();
    assert_eq!(
        env_value(&name).unwrap(),
        Some((format!(r"C:\A;{}", bin.display()), false))
    );
    p.user_path_remove(&bin, data, &names).unwrap();
    assert_eq!(
        env_value(&name).unwrap(),
        Some((r"C:\A".to_string(), false))
    );
}

#[cfg(windows)]
#[test]
fn the_windows_build_is_known() {
    assert!(hub_platform::windows_build().is_some_and(|b| b > 0));
}

#[cfg(unix)]
#[test]
fn there_is_no_windows_build() {
    assert_eq!(hub_platform::windows_build(), None);
}
