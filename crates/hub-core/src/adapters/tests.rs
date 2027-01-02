use std::fs;

use axum::http::StatusCode;
use hub_base::Db;
use hub_base::store::open_partial;
use hub_folders::testing::{git, migrations, repo, worktree};
use hub_live::testing::asker;
use hub_live::tool::ServiceSwitches;
use hub_platform::testing::write_failing_cli;

use super::*;

struct Rig {
    dir: tempfile::TempDir,
    folders: Arc<Folders>,
    log: Log,
}

impl Rig {
    fn new(git: impl FnOnce(&Path) -> PathBuf) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::new(open_partial(dir.path(), &migrations()).unwrap());
        Rig {
            folders: Folders::new(db, Some(git(dir.path())), |_, _| {}),
            log: Log::new(dir.path()),
            dir,
        }
    }

    fn places(&self) -> Places<'_> {
        Places {
            folders: Some(self.folders.clone()),
            log: &self.log,
        }
    }

    fn folder(&self, name: &str) -> PathBuf {
        let folder = self.dir.path().join(name);
        fs::create_dir(&folder).unwrap();
        folder
    }
}

#[tokio::test]
async fn a_worktree_starts_with_the_switches_of_its_project() {
    let rig = Rig::new(|_| git());
    let (main, outside) = (rig.folder("main"), rig.folder("outside"));
    repo(&main);
    let linked = rig.dir.path().join("linked");
    worktree(&main, &linked, "x");

    let places = rig.places();
    let place = async |cwd: &Path| places.at_start(&asker("s1", cwd), true).await;
    let here = place(&main).await;
    let kinds = BTreeMap::from([(here.kind.clone(), false)]);
    let switches = ServiceSwitches {
        projects: BTreeMap::from([(here.project.clone().unwrap(), kinds)]),
        ..ServiceSwitches::starting(true)
    };
    for (cwd, is_on) in [(&main, false), (&linked, false), (&outside, true)] {
        assert_eq!(switches.is_on(&place(cwd).await), is_on, "{cwd:?}");
    }
    assert_eq!(places.of(&asker("s1", &linked)).await, here);
}

#[tokio::test]
async fn when_the_project_is_not_known() {
    let why = "fatal: detected dubious ownership of abcdefghijklmnopqrstuvwxyz0123456789";
    let rig = Rig::new(|dir| write_failing_cli(dir, "git", why, 128).unwrap());
    let asker = asker("s1", &rig.folder("work"));
    let lines = || {
        let log = fs::read_to_string(rig.log.path()).unwrap_or_default();
        let line = "not for its project, as git cannot be read: \
                    fatal: detected dubious ownership of [redacted]";
        log.matches(line).count()
    };
    for (by_project, logged) in [(false, 0), (true, 1)] {
        let place = rig.places().at_start(&asker, by_project).await;
        assert_eq!(place, without_project(&asker));
        assert_eq!(lines(), logged);
    }
}

#[test]
fn a_mail_not_taken_says_what_the_sessions_said() {
    for (said, told) in [
        (SessionError::SessionNotFound, InboxError::SessionNotFound),
        (SessionError::SessionEnded, InboxError::SessionEnded),
        (SessionError::StartedElsewhere, InboxError::StartedElsewhere),
        (
            SessionError::AgentStartFailed("boom".to_string()),
            InboxError::Refused {
                status: StatusCode::FAILED_DEPENDENCY,
                code: "AGENT_START_FAILED",
                message: "boom".to_string(),
            },
        ),
    ] {
        assert_eq!(inbox_error(said), told);
    }
}
