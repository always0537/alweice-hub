use super::*;
use crate::testing::assert_asks_nobody;

#[test]
fn asks_nobody() {
    let (git, root) = (Path::new("git"), Path::new("r"));
    assert_asks_nobody(|ssh_is_set| command(git, root, "origin", ssh_is_set));
}

fn stuck_git(dir: &Path) -> std::path::PathBuf {
    use hub_platform::testing::{CliScript, write_recording_cli};
    let stuck = CliScript {
        stay_after_eof: true,
        ..CliScript::default()
    };
    write_recording_cli(dir, "stuck", &stuck).unwrap()
}

#[tokio::test]
async fn a_remote_that_never_answers_is_given_up() {
    let rig = crate::rig::Rig::new();
    let folder = rig.at("");
    let mut git = rig.reader(&folder).await;
    git.git = stuck_git(&folder);
    let limit = Duration::from_millis(300);
    assert_eq!(fetch(&git, "origin", limit).await, Fetched::TooSlow(limit));
}

#[test]
fn a_slow_remote_is_told_with_the_time_it_had() {
    let slow = Fetched::TooSlow(Duration::from_secs(10));
    let told = "The remote did not answer within 10 seconds";
    assert_eq!(slow.problem().as_deref(), Some(told));
}

#[test]
fn how_long_a_remote_is_not_asked_again() {
    let slow = Fetched::TooSlow(Duration::from_secs(10));
    let failed = Fetched::Failed("no".to_string());
    for (fetched, secs) in [(Fetched::Updated, 30), (failed, 30), (slow, 30 * 60)] {
        let clock = Arc::new(hub_base::clock::ManualClock::new(1_000));
        let last = LastFetches::new(clock.clone());
        assert_eq!(last.recent("r"), None);
        last.keep("r", fetched.clone());
        clock.advance(secs - 1);
        assert_eq!(last.recent("r"), Some(fetched.clone()));
        assert_eq!(last.recent("another"), None);
        clock.advance(1);
        assert_eq!(last.recent("r"), None, "{fetched:?}");
        assert_eq!(last.of("r"), Some(fetched));
    }
}
