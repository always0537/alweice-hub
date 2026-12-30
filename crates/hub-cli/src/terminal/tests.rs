use super::*;

fn folder() -> PathBuf {
    paths::tidy(&std::env::temp_dir().join("Hub Data")).unwrap()
}

fn is_terminal(value: impl AsRef<OsStr>) -> bool {
    is_terminal_of(Some(value.as_ref()), &folder())
}

#[test]
fn a_terminal_is_the_hub_s_only_when_it_names_the_same_folder() {
    assert!(is_terminal(folder()));
    assert!(is_terminal(format!("{}/", folder().display())));
    assert!(!is_terminal(folder().join("other")));
    assert!(!is_terminal(folder().with_file_name("Other")));
    assert!(!is_terminal(""));
    assert!(!is_terminal("Hub Data"));
    assert!(!is_terminal_of(None, &folder()));
}

#[test]
fn case_and_slashes_matter_only_where_the_system_tells_them_apart() {
    let text = folder().display().to_string();
    assert_eq!(is_terminal(text.to_uppercase()), cfg!(windows));
    if cfg!(windows) {
        assert!(is_terminal(text.replace('\\', "/")));
    }
}

#[test]
fn the_last_line_with_text_is_the_reason() {
    assert_eq!(
        last_line("Stopped.\nPort 1 is in use.\r\n\n  \n"),
        "Port 1 is in use."
    );
    assert_eq!(last_line("\n"), "");
}

#[test]
fn only_reports_older_than_a_day_are_removed() {
    let dir = tempfile::tempdir().unwrap();
    let report = |hours: u64| {
        let made = SystemTime::now() - Duration::from_hours(hours);
        format!("alweice-hub-{}.out", Ulid::from_datetime(made))
    };
    let (old, new) = (report(25), report(23));
    let kept = [
        new.clone(),
        format!("{new}.code"),
        old.replace(".out", ".txt"),
        "alweice-hub-mine.out".to_string(),
    ];
    for name in kept.iter().chain([&old, &format!("{old}.code")]) {
        fs::write(dir.path().join(name), "").unwrap();
    }
    remove_left_behind(dir.path());
    let mut left: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    let mut kept = kept.to_vec();
    kept.sort();
    assert_eq!(left, kept);
}
