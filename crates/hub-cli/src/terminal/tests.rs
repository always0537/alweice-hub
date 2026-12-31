use clap::Parser;

use super::*;
use crate::Cli;

fn folder() -> PathBuf {
    paths::tidy(&std::env::temp_dir().join("Hub Data")).unwrap()
}

fn is_terminal(value: impl AsRef<OsStr>) -> bool {
    names_folder(Some(value.as_ref()), &folder())
}

#[test]
fn a_terminal_is_the_hub_s_only_when_it_names_the_same_folder() {
    assert!(is_terminal(folder()));
    assert!(is_terminal(format!("{}/", folder().display())));
    assert!(!is_terminal(folder().join("other")));
    assert!(!is_terminal(folder().with_file_name("Other")));
    assert!(!is_terminal(""));
    assert!(!is_terminal("Hub Data"));
    assert!(!names_folder(None, &folder()));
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

#[test]
fn a_conversation_is_told_from_a_terminal() {
    let (here, elsewhere) = (folder(), folder().join("other"));
    let place = |session: Option<&PathBuf>, terminal: Option<&PathBuf>| {
        let variable = |name: &str| match name {
            "ALWEICE_HUB_SESSION" => session.map(|folder| folder.clone().into_os_string()),
            "ALWEICE_HUB_TERMINAL" => terminal.map(|folder| folder.clone().into_os_string()),
            other => panic!("{other}"),
        };
        place_in(variable, &here)
    };
    assert_eq!(place(None, None), None);
    assert_eq!(place(Some(&here), None), Some(Place::Conversation));
    assert_eq!(place(None, Some(&here)), Some(Place::Terminal));
    assert_eq!(place(Some(&elsewhere), None), None);
    assert_eq!(place(Some(&elsewhere), Some(&here)), Some(Place::Terminal));
    assert_eq!(place(Some(&here), Some(&here)), Some(Place::Conversation));
}

#[test]
fn what_stops_the_hub_runs_outside_and_says_so() {
    let said = |line: &str| {
        let args = std::iter::once("alweice-hub").chain(line.split(' '));
        let outside = Cli::try_parse_from(args).ok().unwrap().command.outside();
        outside.map(|outside| {
            [Place::Conversation, Place::Terminal].map(|place| outside.notice(place))
        })
    };
    let both =
        |text: &str| Some(["conversation", "terminal"].map(|place| text.replace("PLACE", place)));
    let restarting = both("Restarting. This PLACE ends now.");
    assert_eq!(said("restart"), restarting);
    let updating = both("Updating in the background. This PLACE ends when Alweice Hub restarts.");
    assert_eq!(said("update"), updating);
    let installing = both("Installing. This PLACE ends when Alweice Hub restarts.");
    assert_eq!(said("install --port auto"), installing);
    let uninstalling = both("This page closes when Alweice Hub is removed.");
    assert_eq!(said("uninstall --purge"), uninstalling);
    for line in [
        "install --update",
        "update --result-file x",
        "update --background",
        "update --background --prepare",
        "update --recover",
        "start",
        "stop",
        "status",
    ] {
        assert_eq!(said(line), None, "{line}");
    }
}
