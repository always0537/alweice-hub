#![cfg(windows)]

use std::time::{SystemTime, UNIX_EPOCH};

fn real_os() -> bool {
    std::env::var("HUB_TEST_REAL_OS").as_deref() == Ok("1")
}

fn suffix() -> String {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{}-{nanos}-{n}", std::process::id())
}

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

    assert!(!p.user_path_contains(&bin, data, &names));
    assert!(p.user_path_add(&bin, data, &names).unwrap());
    assert_eq!(
        env_value(&name).unwrap(),
        Some((bin.display().to_string(), true))
    );
    p.user_path_remove(&bin, data, &names).unwrap();
    assert_eq!(env_value(&name).unwrap(), None, "an empty value is removed");

    let before = r"%USERPROFILE%\tools;C:\Other";
    set_env_value(&name, before, true).unwrap();
    assert!(p.user_path_add(&bin, data, &names).unwrap());
    assert!(!p.user_path_add(&bin, data, &names).unwrap());
    let (text, expand) = env_value(&name).unwrap().unwrap();
    assert_eq!(text, format!("{before};{}", bin.display()));
    assert!(expand);
    assert_eq!(text.matches(&*bin.display().to_string()).count(), 1);
    assert!(p.user_path_contains(&bin, data, &names));
    let upper = std::path::PathBuf::from(format!("{}\\", bin.display()).to_uppercase());
    assert!(!p.user_path_add(&upper, data, &names).unwrap());

    p.user_path_remove(&bin, data, &names).unwrap();
    assert_eq!(env_value(&name).unwrap(), Some((before.to_string(), true)));
    assert!(!p.user_path_contains(&bin, data, &names));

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
