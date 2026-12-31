use futures_util::FutureExt;
use hub_base::clock::ManualClock;
use hub_base::store::open_partial;
use hub_base::testing::wait_until;
use hub_platform::pty::FakePtyHost;
use serde_json::Value;
use tokio::time::advance;

use super::*;
use crate::testing::migrations;
use crate::viewer::ToSend;

const START: i64 = 1_800_000_000;

struct Hub {
    dir: tempfile::TempDir,
    clock: Arc<ManualClock>,
    pty: FakePtyHost,
    terminals: Arc<Terminals>,
}

fn elsewhere(launch: Option<Launch>) -> Caller {
    Caller::Elsewhere {
        launch,
        tools: None,
    }
}

impl Hub {
    fn new() -> Hub {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::new(open_partial(dir.path(), &migrations()).unwrap());
        let clock = Arc::new(ManualClock::new(START));
        let pty = FakePtyHost::default();
        let terminals = Arc::new(Terminals {
            db: db.clone(),
            log: Log::new(dir.path()),
            clock: clock.clone(),
            bus: Arc::new(Bus::new()),
            folders: Folders::new(db, None, |_, _| {}),
            pty: Arc::new(pty.clone()),
            home: dir.path().to_path_buf(),
            data_dir: dir.path().to_path_buf(),
            hooks: Hooks::default(),
            list: Mutex::default(),
            stopping: RwLock::new(false),
        });
        Hub {
            dir,
            clock,
            pty,
            terminals,
        }
    }

    fn create(&self) -> String {
        let cwd = self.dir.path().to_str().unwrap();
        let made = self.terminals.create("cmd", cwd, &Caller::Here);
        made.unwrap().0.id
    }

    fn watch(&self, id: &str) -> Watched {
        self.terminals.watch(id, &Caller::Here).unwrap()
    }

    fn typed_at_kept(&self) -> Option<i64> {
        let sql = "SELECT last_typed_at FROM terminals";
        let read = |conn: &mut Connection| conn.query_row(sql, [], |row| row.get(0));
        self.terminals.db.call_blocking(read).unwrap()
    }

    fn times_told(&self) -> Vec<Value> {
        let mut events = self.terminals.bus.subscribe(0, None);
        let mut times = Vec::new();
        while let Some(Some(event)) = events.next().now_or_never() {
            let event = json!(*event);
            if event["type"] == PATCH && event["data"].get("lastTypedAt").is_some() {
                times.push(event["data"]["lastTypedAt"].clone());
            }
        }
        times
    }
}

fn sent_away(watched: &Watched) -> Option<u16> {
    watched.viewer.sent_away().now_or_never()
}

#[test]
fn a_new_owner_makes_everyone_connect_again() {
    let hub = Hub::new();
    let id = hub.create();
    let watching = [hub.watch(&id), hub.watch(&id)];
    hub.terminals.take_over(&id, &Caller::Here).unwrap();
    assert!(watching.iter().all(|w| w.viewer.is_owner()));
    assert_eq!(watching.each_ref().map(sent_away), [None, None]);

    let taken = hub.terminals.take_over(&id, &elsewhere(None)).unwrap();
    let again = Some(CONNECT_AGAIN);
    assert_eq!(watching.each_ref().map(sent_away), [again, again]);
    let now = hub.watch(&id);
    assert!(!now.viewer.is_owner());
    assert_eq!(sent_away(&now), None);
    let guessed = Some(Launch::from_header("guessed"));
    for (launch, is_owner) in [(taken.1, true), (guessed, false), (None, false)] {
        let there = hub.terminals.watch(&id, &elsewhere(launch)).unwrap();
        assert_eq!(there.viewer.is_owner(), is_owner);
    }

    hub.pty.opened()[0].exit();
    wait_until("the end", || {
        let terminal = hub.terminals.find(&id).unwrap();
        terminal.state().run.is_none()
    });
    let late = hub.watch(&id);
    hub.terminals.start(&id, &Caller::Here).unwrap();
    assert_eq!([&now, &late].map(sent_away), [again, again]);
    let started = hub.watch(&id);
    assert!(started.viewer.is_owner());
    assert_eq!(sent_away(&started), None);
}

#[test]
fn a_removed_terminal_says_so() {
    let hub = Hub::new();
    let id = hub.create();
    let watching = [hub.watch(&id), hub.watch(&id)];
    hub.terminals.remove(&id, false).unwrap();
    let removed = Some(REMOVED);
    assert_eq!(watching.each_ref().map(sent_away), [removed, removed]);
    for gone in [id.as_str(), "nope"] {
        let refused = hub.terminals.watch(gone, &Caller::Here).err();
        assert!(matches!(refused, Some(TerminalError::NotFound)));
    }
}

#[test]
fn a_terminal_the_hub_ended_has_no_screen_after_a_restart() {
    let terminal = Terminal::new(Record {
        id: "t1".to_string(),
        name: "cmd".to_string(),
        shell: "cmd".to_string(),
        cwd: String::new(),
        created_at: START,
        last_typed_at: None,
        pinned_at: None,
        end_reason: Some(EndReason::HubStopped),
    });
    let viewer = terminal.state().display.join(false);
    let first = viewer.next().now_or_never();
    assert!(matches!(first, Some(ToSend::Ended(EndReason::HubStopped))));
}

#[tokio::test(start_paused = true)]
async fn the_time_of_typing_is_told_and_kept_now_and_then() {
    let hub = Hub::new();
    let id = hub.create();
    let terminal = hub.terminals.find(&id).unwrap();
    let type_after = async |secs: u64| {
        advance(Duration::from_secs(secs)).await;
        hub.clock.advance(secs as i64);
        hub.terminals.note_typing(&terminal);
    };
    assert_eq!((hub.times_told(), hub.typed_at_kept()), (vec![], None));
    type_after(0).await;
    type_after(9).await;
    assert_eq!(hub.times_told(), [START]);
    type_after(1).await;
    assert_eq!(hub.times_told(), [START, START + 10]);
    type_after(49).await;
    assert_eq!(hub.typed_at_kept(), Some(START));
    type_after(1).await;
    assert_eq!(hub.typed_at_kept(), Some(START + 60));

    type_after(1).await;
    assert_eq!(hub.typed_at_kept(), Some(START + 60));
    hub.pty.opened()[0].refuse_to_end(true);
    hub.terminals.stop();
    assert_eq!(hub.typed_at_kept(), Some(START + 61));
}
