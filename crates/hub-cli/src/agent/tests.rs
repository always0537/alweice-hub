use std::path::Path;

use clap::{CommandFactory, Parser};
use hub_client::{Candidate, FoundCli};

use super::*;

fn agent(name: &str, status: &str, hint: Option<&str>, default: bool) -> Agent {
    Agent {
        id: "01".into(),
        name: name.into(),
        kind: "claude".into(),
        kind_name: "Claude Code".into(),
        is_default_dir: default,
        dir_path: "/h/.claude".into(),
        status: status.into(),
        hint: hint.map(Into::into),
    }
}

#[test]
fn empty_list() {
    assert_eq!(list_text(&[]), "No agents yet.\n");
}

#[test]
fn wide_names_keep_the_columns_lined_up() {
    let agents = [
        agent("工作帳號", "ok", None, true),
        agent("work", "ok", None, true),
    ];
    assert_eq!(
        list_text(&agents),
        "NAME      TYPE    FOLDER                STATUS\n\
         工作帳號  claude  /h/.claude (default)  Ready\n\
         work      claude  /h/.claude (default)  Ready\n"
    );
}

#[test]
fn list_table_with_hints() {
    let agents = [
        agent("work", "ok", None, true),
        agent(
            "personal account",
            "not_signed_in",
            Some("Sign in from Agent settings."),
            false,
        ),
        agent(
            "x",
            "cli_not_found",
            Some("claude not found on PATH."),
            false,
        ),
        agent("y", "dir_missing", Some("gone"), false),
    ];
    assert_eq!(
        list_text(&agents),
        "NAME              TYPE    FOLDER                STATUS\n\
         work              claude  /h/.claude (default)  Ready\n\
         personal account  claude  /h/.claude            Not signed in\n\
         \x20 → Sign in from Agent settings.\n\
         x                 claude  /h/.claude            CLI not found\n\
         \x20 → claude not found on PATH.\n\
         y                 claude  /h/.claude            Folder missing\n\
         \x20 → gone\n"
    );
}

#[test]
fn scan_text_lists_clis_and_folders() {
    let scan = ScanResult {
        clis: vec![
            FoundCli {
                kind: "claude".into(),
                kind_name: "Claude Code".into(),
                path: "/bin/claude".into(),
                version: Some("2.1.337".into()),
            },
            FoundCli {
                kind: "agy".into(),
                kind_name: "Antigravity CLI".into(),
                path: "/usr/local/bin/agy".into(),
                version: None,
            },
        ],
        candidates: vec![
            Candidate {
                kind: "claude".into(),
                dir: None,
                label: "~/.claude (default)".into(),
            },
            Candidate {
                kind: "claude".into(),
                dir: Some("/h/.claude-p".into()),
                label: "~/.claude-p".into(),
            },
        ],
    };
    assert_eq!(
        scan_text(&scan),
        "Detected CLIs:\n\
         \x20 Claude Code      /bin/claude         2.1.337\n\
         \x20 Antigravity CLI  /usr/local/bin/agy  unknown version\n\
         Folders:\n\
         \x20 ~/.claude (default)\n\
         \x20 ~/.claude-p\n"
    );
}

#[test]
fn scan_text_without_clis() {
    let scan = ScanResult {
        clis: vec![],
        candidates: vec![],
    };
    assert_eq!(scan_text(&scan), "No supported CLI found.\nFolders:\n");
}

#[test]
fn dir_arguments() {
    let cwd = std::env::current_dir().unwrap();
    assert_eq!(dir_argument(None, &cwd), None);
    assert_eq!(dir_argument(Some(""), &cwd), None);
    assert_eq!(
        dir_argument(Some("~/.claude-x"), &cwd).as_deref(),
        Some("~/.claude-x")
    );
    assert_eq!(dir_argument(Some("~"), &cwd).as_deref(), Some("~"));
    let absolute = cwd.join("abs").display().to_string();
    assert_eq!(dir_argument(Some(&absolute), &cwd), Some(absolute.clone()));
    let relative = dir_argument(Some("./x"), &cwd).unwrap();
    assert!(Path::new(&relative).is_absolute(), "{relative}");
    assert!(Path::new(&relative).starts_with(&cwd), "{relative}");
}

fn session(agent_id: &str) -> Session {
    session_in(agent_id, "ended")
}

fn session_in(agent_id: &str, state: &str) -> Session {
    Session {
        id: "S".into(),
        agent_id: agent_id.into(),
        agent_name: "Work".into(),
        kind_name: "Claude Code".into(),
        agent_session_id: "8f1c".into(),
        cwd: "/w".into(),
        title: "T".into(),
        updated_at: 0,
        state: state.into(),
    }
}

#[test]
fn session_count_rules() {
    let sessions = vec![session("A"), session("B"), session("A")];
    assert_eq!(session_count(Ok(sessions), "A"), Some((2, 0)));
    assert_eq!(session_count(Ok(Vec::new()), "A"), Some((0, 0)));
    assert_eq!(session_count(Err(ClientError::NotResponding), "A"), None);
    let not_found = ClientError::Api {
        status: 404,
        code: "NOT_FOUND".into(),
        message: "Not found.".into(),
    };
    assert_eq!(session_count(Err(not_found), "A"), None);
}

#[test]
fn remove_question_counts_running_sessions() {
    assert_eq!(
        remove_question("Work", Some((3, 2))),
        "Remove \"Work\"? This only removes it from Alweice Hub. Its 3 session(s) will also be \
         removed from the list. 2 of them are running and will be ended."
    );
    assert_eq!(
        remove_question("Work", Some((3, 0))),
        "Remove \"Work\"? This only removes it from Alweice Hub. Its 3 session(s) will also be \
         removed from the list."
    );
    let plain = "Remove \"Work\"? This only removes it from Alweice Hub.";
    assert_eq!(remove_question("Work", Some((0, 0))), plain);
    assert_eq!(remove_question("Work", None), plain);
}

#[test]
fn session_count_counts_running() {
    let sessions = vec![
        session_in("A", "running"),
        session_in("A", "waiting"),
        session_in("A", "ended"),
        session_in("B", "running"),
    ];
    assert_eq!(session_count(Ok(sessions), "A"), Some((3, 2)));
    assert_eq!(
        session_count(Ok(vec![session_in("B", "running")]), "A"),
        Some((0, 0))
    );
    assert_eq!(session_count(Err(ClientError::NotResponding), "A"), None);
}

#[derive(clap::Parser)]
struct Cli {
    #[command(subcommand)]
    command: AgentCommand,
}

#[test]
fn the_workers_of_its_leads_go_only_when_asked_for() {
    let asked = |args: &[&str]| {
        let args = ["agent", "remove", "Work"].iter().chain(args);
        match Cli::try_parse_from(args).map(|cli| cli.command) {
            Ok(AgentCommand::Remove { with_workers, .. }) => workers_of_its_leads(with_workers),
            _ => panic!("not read as a removal"),
        }
    };
    assert_eq!(asked(&[]), WorkersOfItsLeads::Keep);
    assert_eq!(asked(&["--yes"]), WorkersOfItsLeads::Keep);
    assert_eq!(asked(&["--with-workers"]), WorkersOfItsLeads::Remove);

    let mut remove = Cli::command();
    let remove = remove.find_subcommand_mut("remove").unwrap();
    let help = remove.render_long_help().to_string();
    assert!(help.contains("--with-workers"), "{help}");
}

#[test]
fn what_is_left_after_a_removal_that_stopped() {
    let left = [NotRemoved {
        title: "Fix tests".into(),
        message: "Try again.".into(),
    }];
    assert_eq!(
        not_removed("Work", &left),
        "\"Work\" was not removed. Run the command again to go on.\n  Fix tests: Try again."
    );
}
