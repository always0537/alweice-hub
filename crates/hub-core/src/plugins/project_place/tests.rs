use super::*;
use crate::plugins::folder::tests::link;

fn listed(key: &str, root: &Path, is_repo: bool) -> Listed {
    Listed {
        key: key.to_string(),
        name: "x".to_string(),
        root: root.to_path_buf(),
        is_repo,
    }
}

#[test]
fn finds_only_listed_projects() {
    let dir = tempfile::tempdir().unwrap();
    let (repo, bare, plain) = ["repo", "bare", "plain"].map(|n| dir.path().join(n)).into();
    for folder in [&repo.join(".git"), &bare, &plain] {
        fs::create_dir_all(folder).unwrap();
    }
    let gone = dir.path().join("gone");
    let projects = [
        listed("r", &repo, true),
        listed("b", &bare, true),
        listed("p", &plain, false),
        listed("g", &gone, false),
    ];
    // A path is no key, nor is a part of one.
    for key in ["", "x", "R", "r/", "..", repo.to_str().unwrap()] {
        assert_eq!(Place::listed(&projects, key), None, "{key}");
    }
    let found = |key: &str| Place::listed(&projects, key).unwrap();
    let place = found("r");
    assert_eq!((place.key(), place.root()), ("r", repo.as_path()));
    assert!(place.is_repo());
    assert_eq!(place.check(), Ok(()));
    assert_eq!(found("p").check(), Ok(()));
    assert_eq!(found("b").check(), Err(ProjectProblem::Missing));
    assert_eq!(found("g").check(), Err(ProjectProblem::Missing));

    assert_eq!(Place::written("r", &repo), place);
    assert!(!Place::written("p", &plain).is_repo());
}

#[test]
fn an_accounts_own_folder_is_no_project() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let other = dir.path().join("accounts/other");
    let work = dir.path().join("work");
    for folder in [&home.join(".claude/deep"), &other.join("deep"), &work] {
        fs::create_dir_all(folder).unwrap();
    }
    let env = AgentEnv {
        home: home.clone(),
        search_path: None,
    };
    let record = Record {
        id: "a".to_string(),
        kind: "claude".to_string(),
        dir: Some(other.to_str().unwrap().to_string()),
        name: "A".to_string(),
    };
    let accounts = AccountFolders::of(&env, &[record], &Kinds::new(hub_agent::adapters::ALL));
    let check = |root: &Path, path: &str| {
        let place = Place::written("x", root);
        place.check_paths(&[path.to_string()].into(), &accounts)
    };
    let (claude, codex) = (".claude/settings.local.json", ".codex/config.toml");
    let refused = Err(ProjectProblem::AccountFolder);
    // Also the one of an agent that is not registered, or not even there.
    assert_eq!(check(&home, claude), refused);
    assert_eq!(check(&home, codex), refused);
    assert_eq!(check(&home, ".agents/plugins.json"), Ok(()));
    // In one, or it is one.
    for root in [&other, &other.join("deep"), &home.join(".claude/deep")] {
        assert_eq!(check(root, claude), refused, "{}", root.display());
    }
    // Called alike.
    assert_eq!(check(&work, claude), Ok(()));
    assert_eq!(check(&dir.path().join("accounts"), claude), Ok(()));
    // By another way.
    let way = dir.path().join("way");
    assert!(link(&home, &way));
    assert_eq!(check(&way, claude), refused);
    let ignores_case = hub_platform::dir_key(Path::new("A")) == "a";
    if ignores_case {
        let upper = PathBuf::from(home.to_str().unwrap().to_uppercase());
        assert_eq!(check(&upper, claude), refused);
    }
    // Nothing is to be written.
    let place = Place::written("x", &home);
    assert_eq!(place.check_paths(&BTreeSet::new(), &accounts), Ok(()));
}
