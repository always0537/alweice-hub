//! When agy is asked whether it is signed in, how, and what is kept of its answer. The clock
//! and the asking are the tests' own; no agy is run.

use std::cell::Cell;
use std::ffi::OsStr;
use std::fs;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Barrier, mpsc};

use super::*;

fn never() -> bool {
    panic!("agy was asked")
}

#[test]
fn either_file_means_signed_in() {
    for name in ["antigravity-oauth-token", "antigravity-oauth-token-unified"] {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join(".gemini").join("antigravity-cli");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(name), "").unwrap();
        assert!(
            Answers::default().signed_in(home.path(), Instant::now, never),
            "{name}"
        );
    }
}

#[test]
fn another_file_is_not_a_sign_in() {
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join(".gemini").join("antigravity-cli");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("antigravity-oauth-token-unified-session"), "").unwrap();
    assert!(!Answers::default().signed_in(home.path(), Instant::now, || false));
}

#[test]
fn the_answer_is_kept_for_30_seconds() {
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let answers = Answers::default();
    let clock = Cell::new(Instant::now());
    let now = || clock.get();
    for answer in [false, true] {
        assert_eq!(answers.signed_in(one.path(), now, || answer), answer);
        clock.set(clock.get() + Duration::from_millis(29_999));
        assert_eq!(answers.signed_in(one.path(), now, never), answer);
        clock.set(clock.get() + Duration::from_millis(1));
    }

    // Each home folder has its own.
    assert!(!answers.signed_in(one.path(), now, || false));
    assert!(answers.signed_in(two.path(), now, || true));
    assert!(!answers.signed_in(one.path(), now, never));
    assert!(answers.signed_in(two.path(), now, never));
}

#[test]
fn checks_at_once_ask_once() {
    let home = tempfile::tempdir().unwrap();
    let answers = Answers::default();
    let asked = AtomicUsize::new(0);
    let together = Barrier::new(8);
    let got: Vec<bool> = std::thread::scope(|s| {
        let checks: Vec<_> = (0..8)
            .map(|_| {
                s.spawn(|| {
                    together.wait();
                    answers.signed_in(home.path(), Instant::now, || {
                        asked.fetch_add(1, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(200));
                        true
                    })
                })
            })
            .collect();
        checks.into_iter().map(|c| c.join().unwrap()).collect()
    });
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(got, [true; 8]);
}

#[test]
fn a_change_forgets_the_answer() {
    let home = tempfile::tempdir().unwrap();
    let answers = Answers::default();
    assert!(!answers.signed_in(home.path(), Instant::now, || false));
    answers.forget(home.path());
    assert!(answers.signed_in(home.path(), Instant::now, || true));
    answers.forget(home.path());

    // Forgotten while agy runs. The running one gives up waiting by itself, so a `forget` that
    // waits for it fails the test instead of hanging it.
    let (started, has_started) = mpsc::channel();
    let (finish, may_finish) = mpsc::channel::<()>();
    let finished = AtomicBool::new(false);
    std::thread::scope(|s| {
        let (answers, finished, home) = (&answers, &finished, home.path());
        let running = s.spawn(move || {
            answers.signed_in(home, Instant::now, || {
                started.send(()).unwrap();
                let _ = may_finish.recv_timeout(Duration::from_secs(10));
                finished.store(true, Ordering::SeqCst);
                false
            })
        });
        has_started.recv().unwrap();
        answers.forget(home);
        assert!(!finished.load(Ordering::SeqCst), "it waited");
        assert!(answers.signed_in(home, Instant::now, || true));
        assert!(!finished.load(Ordering::SeqCst), "the check waited");
        finish.send(()).unwrap();
        assert!(!running.join().unwrap());
    });
    assert!(answers.signed_in(home.path(), Instant::now, never));
}

#[test]
fn how_agy_is_asked() {
    let (agy, home) = (Path::new("/bin/agy"), Path::new("/home/someone"));
    let cmd = status_command(agy, home);
    assert_eq!(cmd.get_program(), agy);
    assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["login", "--status"]);
    assert_eq!(
        cmd.get_envs().collect::<Vec<_>>(),
        [(
            OsStr::new("AGY_CLI_DISABLE_AUTO_UPDATE"),
            Some(OsStr::new("true"))
        )]
    );
    assert_eq!(cmd.get_current_dir(), Some(home));
    assert_eq!(LIMIT, Duration::from_secs(5));
}

#[test]
fn the_email_in_the_status_line() {
    assert_eq!(
        email_in("Signed in as user@example.com (Google OAuth).").as_deref(),
        Some("user@example.com")
    );
    for line in [
        "Signed in as user@example.com",
        "Signed in as someone (Google OAuth).",
        "Signed in as  (Google OAuth).",
        "user@example.com (Google OAuth).",
        "1.6.3",
        "",
    ] {
        assert_eq!(email_in(line), None, "{line}");
    }
}
