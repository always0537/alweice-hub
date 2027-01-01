use std::sync::mpsc;

use futures_util::FutureExt;
use tempfile::TempDir;

use super::*;
use hub_base::auth::EXTEND_EVERY_SECS;
use hub_base::config::CoreConfig;
use hub_base::lock::LOCK_AFTER_SECS;
use hub_base::log::Log;
use hub_base::{BaseHooks, Db, store};

const ID: &str = "sign-in";
const NOW: i64 = 1_800_000_000;
const NEVER: Duration = Duration::from_secs(100_000);
const EXPIRES_AFTER: Duration = Duration::from_secs(1000);
const OFTEN: Duration = Duration::from_millis(50);

struct PausedClock(Instant);

impl Clock for PausedClock {
    fn now(&self) -> i64 {
        NOW + self.0.elapsed().as_secs() as i64
    }
}

struct Rig {
    _data: TempDir,
    auth: AuthState,
    clock: Arc<dyn Clock>,
    closing: watch::Sender<bool>,
}

impl Rig {
    fn new() -> Rig {
        let clock = Arc::new(PausedClock(Instant::now()));
        let data = tempfile::tempdir().unwrap();
        let config = CoreConfig {
            home: None,
            data_dir: data.path().to_path_buf(),
            clock: clock.clone(),
            token: String::new(),
            proxy_origins: Vec::new(),
            askpass_exe: Default::default(),
            computer_name: String::new(),
            search_path: None,
        };
        let conn = store::open_all(data.path(), &store::MIGRATIONS[..1]).unwrap();
        let log = Log::new(data.path());
        let auth = AuthState::new(7801, config, Db::new(conn), log, BaseHooks::default());
        auth.locks.start(ID, clock.now());
        let rig = Rig {
            _data: data,
            auth,
            clock,
            closing: watch::Sender::new(false),
        };
        rig.sql(&format!(
            "INSERT INTO login_sessions VALUES ('{ID}', {}, 0)",
            NOW + EXPIRES_AFTER.as_secs() as i64
        ));
        rig
    }

    fn sql(&self, sql: &str) {
        self.auth
            .db
            .call_blocking(|c| c.execute_batch(sql))
            .unwrap();
    }

    fn hold_database(&self) -> mpsc::Sender<()> {
        let (held_tx, held) = mpsc::channel();
        let (free, free_rx) = mpsc::channel();
        let db = self.auth.db.clone();
        std::thread::spawn(move || {
            db.call_blocking(|_| {
                held_tx.send(()).unwrap();
                let _ = free_rx.recv();
                Ok(())
            })
        });
        held.recv().unwrap();
        free
    }

    fn delete_sign_in(&self) {
        self.sql("DELETE FROM login_sessions");
    }

    fn watch(&self, sign_in: Option<&str>, every: Duration) -> SignInWatch {
        let sign_in = sign_in.map(str::to_string);
        let closing = self.closing.subscribe();
        SignInWatch::new(&self.auth, self.clock.clone(), sign_in, closing, every)
    }

    fn unreadable_checks(&self) -> usize {
        let log = std::fs::read_to_string(self.auth.log.path()).unwrap_or_default();
        log.matches("Cannot check a sign-in: ").count()
    }
}

async fn ended(watch: &mut SignInWatch) -> u16 {
    let ended = tokio::time::timeout(NEVER, watch.ended());
    ended.await.expect("the watch did not end")
}

async fn stays(watch: &mut SignInWatch, during: Duration) {
    let ended = tokio::time::timeout(during, watch.ended()).await;
    assert!(ended.is_err(), "ended with {ended:?}");
}

#[tokio::test(start_paused = true)]
async fn a_gone_sign_in_ends_the_watch() {
    let expired = format!("UPDATE login_sessions SET expires_at = {NOW}");
    for gone in ["DELETE FROM login_sessions", &expired] {
        let rig = Rig::new();
        let mut watch = rig.watch(Some(ID), OFTEN);
        stays(&mut watch, OFTEN * 4).await;
        rig.sql(gone);
        assert_eq!(ended(&mut watch).await, SIGNED_OUT, "{gone}");
    }
}

#[tokio::test(start_paused = true)]
async fn locking_ends_the_watch_at_once() {
    let rig = Rig::new();
    let mut watch = rig.watch(Some(ID), NEVER);
    stays(&mut watch, OFTEN).await;
    let locked_at = Instant::now();
    rig.auth.locks.lock(ID);
    assert_eq!(ended(&mut watch).await, LOCKED);
    assert!(locked_at.elapsed() < OFTEN);

    let mut made_while_locked = rig.watch(Some(ID), NEVER);
    assert_eq!(ended(&mut made_while_locked).await, LOCKED);
    assert!(locked_at.elapsed() < OFTEN);
}

#[tokio::test(start_paused = true)]
async fn the_time_to_lock_ends_the_watch() {
    let rig = Rig::new();
    assert_eq!(ended(&mut rig.watch(Some(ID), NEVER)).await, LOCKED);
    let waited = rig.clock.now() - NOW;
    assert!(
        (LOCK_AFTER_SECS..LOCK_AFTER_SECS + 2).contains(&waited),
        "{waited}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_gone_sign_in_comes_before_the_lock() {
    let rig = Rig::new();
    let mut watch = rig.watch(Some(ID), NEVER);
    stays(&mut watch, OFTEN).await;
    rig.delete_sign_in();
    rig.auth.locks.lock(ID);
    assert_eq!(ended(&mut watch).await, SIGNED_OUT);
}

#[tokio::test(start_paused = true)]
async fn without_a_sign_in_only_the_stop_counts() {
    let rig = Rig::new();
    let mut watch = rig.watch(None, OFTEN);
    rig.delete_sign_in();
    rig.auth.locks.lock(ID);
    stays(&mut watch, EXPIRES_AFTER).await;
    rig.closing.send_replace(true);
    assert_eq!(ended(&mut watch).await, AWAY);
}

#[tokio::test(start_paused = true)]
async fn a_database_that_cannot_be_read_ends_nothing() {
    let rig = Rig::new();
    let mut watch = rig.watch(Some(ID), OFTEN);
    rig.sql("ALTER TABLE login_sessions RENAME TO away");
    stays(&mut watch, OFTEN * 4).await;
    assert!(rig.unreadable_checks() >= 2);
    rig.sql("ALTER TABLE away RENAME TO login_sessions");
    stays(&mut watch, OFTEN * 4).await;
    rig.delete_sign_in();
    assert_eq!(ended(&mut watch).await, SIGNED_OUT);
}

#[tokio::test(start_paused = true)]
async fn an_unreadable_database_is_not_asked_without_a_pause() {
    let rig = Rig::new();
    rig.auth.locks.start(ID, NOW - LOCK_AFTER_SECS);
    rig.sql("ALTER TABLE login_sessions RENAME TO away");
    let mut watch = rig.watch(Some(ID), NEVER);
    stays(&mut watch, NEVER / 2).await;
    assert_eq!(rig.unreadable_checks(), 1);
}

async fn ended_in_pieces(watch: &mut SignInWatch) -> u16 {
    let pieces = async {
        loop {
            let piece = tokio::time::timeout(Duration::from_millis(10), watch.ended());
            if let Ok(code) = piece.await {
                return code;
            }
        }
    };
    let ended = tokio::time::timeout(NEVER, pieces);
    ended.await.expect("the watch did not end")
}

#[tokio::test(start_paused = true)]
async fn the_watch_can_be_cancelled() {
    let rig = Rig::new();
    let mut checked_often = rig.watch(Some(ID), OFTEN * 4);
    stays(&mut checked_often, OFTEN).await;
    rig.delete_sign_in();
    assert_eq!(ended_in_pieces(&mut checked_often).await, SIGNED_OUT);

    let rig = Rig::new();
    rig.auth.locks.start(ID, NOW - LOCK_AFTER_SECS + 2);
    let mut due_to_lock = rig.watch(Some(ID), NEVER);
    assert_eq!(ended_in_pieces(&mut due_to_lock).await, LOCKED);
}

#[tokio::test(start_paused = true)]
async fn a_check_goes_on_after_the_watch_was_cancelled() {
    let rig = Rig::new();
    let mut watch = rig.watch(Some(ID), NEVER);
    stays(&mut watch, OFTEN).await;
    let free = rig.hold_database();
    rig.auth.locks.lock(ID);
    for _ in 0..3 {
        assert_eq!(watch.ended().now_or_never(), None);
    }
    free.send(()).unwrap();
    assert_eq!(ended(&mut watch).await, LOCKED);
}

#[tokio::test(start_paused = true)]
async fn a_sign_in_that_goes_during_a_check_is_not_a_lock() {
    let rig = Rig::new();
    let mut watch = rig.watch(Some(ID), NEVER);
    let free = rig.hold_database();
    assert_eq!(watch.ended().now_or_never(), None);
    tokio::time::advance(EXPIRES_AFTER).await;
    free.send(()).unwrap();
    assert_eq!(ended(&mut watch).await, SIGNED_OUT);
}

#[tokio::test(start_paused = true)]
async fn rechecks_do_not_extend_the_sign_in() {
    let rig = Rig::new();
    let expires_at = NOW + EXTEND_EVERY_SECS * 4;
    rig.sql(&format!(
        "UPDATE login_sessions SET expires_at = {expires_at}, extended_at = {NOW}"
    ));
    let row = || {
        let sql = "SELECT expires_at, extended_at FROM login_sessions";
        let db = &rig.auth.db;
        db.call_blocking(|c| c.query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?))))
            .unwrap()
    };
    let mut watch = rig.watch(Some(ID), Duration::from_secs(1));
    stays(
        &mut watch,
        Duration::from_secs(EXTEND_EVERY_SECS as u64 * 3),
    )
    .await;
    assert_eq!(row(), (expires_at, NOW));
    assert_eq!(ended(&mut watch).await, 4401);
    assert!(rig.clock.now() >= expires_at);
    assert_eq!(row(), (expires_at, NOW));
}
