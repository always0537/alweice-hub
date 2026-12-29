use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use hub_base::log::Log;

use super::{Ctx, Target, Turns, hash, write};
use crate::manage::Os;
use crate::manage::protect::Protected;

#[tokio::test(start_paused = true)]
async fn a_file_has_one_turn_at_a_time_and_is_forgotten_after() {
    let turns = Arc::new(Turns::default());
    let first = turns.turn("a".to_string()).await;
    let other = turns.turn("b".to_string()).await;
    let mut waiting = tokio::spawn({
        let turns = turns.clone();
        async move { turns.turn("a".to_string()).await }
    });
    // The paused clock moves on only when nothing is left to run.
    let early = tokio::time::timeout(Duration::from_secs(1), &mut waiting).await;
    assert!(early.is_err());
    drop(first);
    let second = waiting.await.unwrap();
    assert_eq!(turns.kept(), 2);
    drop((second, other));
    assert_eq!(turns.kept(), 0);
}

/// The permission bits of the file at `path` on Linux; 0 on Windows.
fn mode(path: &Path) -> u32 {
    hub_platform::unix_mode(&fs::metadata(path).unwrap()).unwrap_or(0)
}

#[test]
fn only_a_new_file_gets_the_mode_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("data");
    fs::create_dir(&data_dir).unwrap();
    let ctx = Ctx {
        protected: Protected::new(Os::Linux, &data_dir, None, &[]),
        log: Log::new(&data_dir),
        data_dir,
        limit: 100,
    };
    let save = |name: &str, base: Option<&str>, new_mode: Option<u32>| {
        let path = dir.path().join(name);
        let target = Target::of(&path).unwrap();
        write(&ctx, &target, base, new_mode, |_| Ok(b"new".to_vec())).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new", "{name}");
        path
    };
    let on_linux = |mode: u32| if cfg!(unix) { mode } else { 0 };

    assert_eq!(mode(&save("private", None, Some(0o600))), on_linux(0o600));

    let plain = dir.path().join("plain");
    fs::write(&plain, "").unwrap();
    assert_eq!(mode(&save("as-any", None, None)), mode(&plain));

    let there = dir.path().join("there");
    fs::write(&there, "old").unwrap();
    hub_platform::set_unix_mode(&there, 0o640).unwrap();
    save("there", Some(&hash(b"old")), Some(0o600));
    assert_eq!(mode(&there), on_linux(0o640));
}
