use super::*;
use crate::testing::assert_asks_nobody;

#[test]
fn asks_nobody() {
    let (git, root) = (Path::new("git"), Path::new("r"));
    assert_asks_nobody(|ssh_is_set| reading_command(git, root, ssh_is_set, &["diff"]));
}

mod what_cannot_be_read {
    use std::fs;

    use hub_platform::testing::{CliScript, write_failing_cli, write_recording_cli};

    use super::*;
    use crate::changes;
    use crate::rig::Rig;

    #[tokio::test]
    async fn a_repo_with_a_broken_config() {
        let rig = Rig::new();
        let repo = rig.repo();
        let git = rig.reader(&repo).await;
        fs::write(repo.join(".git/config"), "[broken\n").unwrap();
        let why = changes::read(&git, |_| None).await.unwrap_err();
        assert!(why.0.contains("bad config"), "{why:?}");
        let e = ApiError::from(why);
        assert_eq!((e.status.as_u16(), e.code), (424, "GIT_UNREADABLE"));
    }

    #[tokio::test]
    async fn a_folder_that_is_no_repo() {
        let rig = Rig::new();
        let message = "This folder is not in a git repository.";
        assert_eq!(rig.unreadable(&rig.at("")).await, message);
    }

    #[tokio::test]
    async fn anything_without_git() {
        let rig = Rig::with_git(None);
        assert_eq!(rig.unreadable(&rig.at("")).await, "git not found");
    }

    #[tokio::test]
    async fn what_git_refuses() {
        let bin = tempfile::tempdir().unwrap();
        let refuses = write_failing_cli(bin.path(), "refuses", "fatal: no", 128).unwrap();
        let rig = Rig::with_git(Some(refuses));
        assert_eq!(rig.unreadable(bin.path()).await, "fatal: no");
    }

    #[tokio::test]
    async fn anything_while_git_does_not_answer() {
        let bin = tempfile::tempdir().unwrap();
        let stuck = CliScript {
            stay_after_eof: true,
            ..CliScript::default()
        };
        let stuck = write_recording_cli(bin.path(), "stuck", &stuck).unwrap();
        let limit = Duration::from_millis(300);
        let mut rig = Rig::with_git(Some(stuck));
        rig.state.limits.time = limit;
        let missed = Deadline::after(limit).missed();
        assert_eq!(rig.unreadable(bin.path()).await, missed.0);
    }

    #[tokio::test]
    async fn the_time_git_had_is_told() {
        let missed = Deadline::after(Duration::from_secs(10)).missed();
        assert_eq!(missed.0, "git did not answer within 10 seconds");
    }
}
