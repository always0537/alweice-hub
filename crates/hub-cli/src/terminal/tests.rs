use clap::Parser;
use hub_platform::FakePlatform;

use super::*;
use crate::{Cli, autostart};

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

fn ctx(platform: &FakePlatform, data_dir: PathBuf) -> Ctx<'_> {
    Ctx {
        platform,
        data_dir,
        names: autostart::names(),
        no_systemd: false,
    }
}

#[test]
fn a_restart_that_fails_says_why_in_the_log() {
    let why = "Port 1 is in use. Use alweice-hub config set port <port> to pick another.";
    let (restart, update) = ("restart", "update");
    for (command, code, is_logged) in [(restart, 1, true), (restart, 0, false), (update, 1, false)]
    {
        let dir = tempfile::tempdir().unwrap();
        let p = FakePlatform::new(dir.path());
        let ctx = ctx(&p, dir.path().join("data"));
        let report = Report {
            output: dir.path().join("report.out"),
        };
        fs::write(&report.output, format!("Stopped.\n{why}\n")).unwrap();
        let told = tell(&ctx, &report.output, &[command.into()], code);
        assert_eq!(told, ExitCode::from(code));
        assert_eq!(report.code(), Some(code));
        let log = fs::read_to_string(paths::log_file(&ctx.data_dir)).unwrap_or_default();
        let line = format!(" ERROR Restart failed: {why}");
        let last = log.lines().last().unwrap_or_default();
        assert_eq!(last.ends_with(&line), is_logged, "{command} {code}: {log}");
    }
}

#[test]
fn the_new_hub_is_not_in_a_terminal() {
    let args = [OsString::from("restart")];
    let command = command(Path::new("alweice-hub"), &args);
    assert_eq!(command.get_program(), "alweice-hub");
    assert_eq!(command.get_args().collect::<Vec<_>>(), args);
    let removed = ["ALWEICE_HUB_SESSION", "ALWEICE_HUB_TERMINAL"];
    let removed = removed.map(|name| (OsStr::new(name), None));
    assert_eq!(command.get_envs().collect::<Vec<_>>(), removed);
}

#[test]
fn what_ends_without_a_word_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    p.state().alive = Some(Default::default());
    let ctx = ctx(&p, dir.path().join("data"));
    let report = Report::create(&p).unwrap();
    let output = report.output.clone();
    assert!(output.exists());
    assert_eq!(follow(&ctx, 7, &report), ExitCode::FAILURE);
    let log = ctx.data_dir.join("logs").join("core.log");
    assert_eq!(
        unfinished(&ctx.data_dir),
        format!("This did not finish. Log: {}", log.display())
    );
    drop(report);
    assert!(!output.exists());
}

#[test]
fn an_update_finds_a_folder_named_from_here() {
    for in_a_service in [false, true] {
        let p = FakePlatform::new("/h");
        let folder = paths::data_dir_or(&p, Some("data".into())).unwrap();
        let ctx = ctx(&p, folder);
        if in_a_service {
            p.write_user_unit(&ctx.names.service, "[Service]").unwrap();
        }
        spawn_outside(&ctx, 7, Path::new("alweice-hub"), &[]).unwrap();
        let spawned = p.state().spawned.clone();
        assert_eq!(spawned[0].under_service.is_some(), in_a_service);
        assert_eq!(ctx.data_dir, spawned[0].cwd.join("data"));
        assert!(ctx.data_dir.is_absolute());
    }
}
