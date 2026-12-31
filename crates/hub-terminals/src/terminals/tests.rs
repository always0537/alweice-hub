use futures_util::FutureExt;
use hub_base::BaseHooks;
use hub_base::clock::ManualClock;
use hub_base::store::open_partial;
use hub_base::testing::{part_env, wait_until};
use hub_platform::pty::{FakePtyHost, Program};
use serde_json::Value;
use tokio::time::advance;

use super::*;
use crate::testing::migrations;
use crate::viewer::ToSend;

const START: i64 = 1_800_000_000;

pub(crate) struct Hub {
    dir: tempfile::TempDir,
    clock: Arc<ManualClock>,
    pub(crate) pty: FakePtyHost,
    pub(crate) terminals: Arc<Terminals>,
}

pub(crate) fn elsewhere(launch: Option<Launch>) -> Caller {
    Caller::Elsewhere {
        launch,
        tools: None,
    }
}

impl Hub {
    pub(crate) fn new() -> Hub {
        Hub::changing(|opened| opened)
    }

    fn changing(change: impl Fn(Opened) -> Opened + Send + Sync + 'static) -> Hub {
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
            pty: Arc::new(Changed(pty.clone(), change)),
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

    pub(crate) fn create(&self) -> String {
        self.create_as(&Caller::Here).unwrap().0.id
    }

    pub(crate) fn create_as(&self, caller: &Caller) -> Result<Launched, TerminalError> {
        let cwd = self.dir.path().to_str().unwrap();
        self.terminals.create("cmd", cwd, caller)
    }

    pub(crate) fn find(&self, id: &str) -> Value {
        let terminal = self.terminals.find(id).unwrap();
        json!(self.terminals.view(&terminal))
    }

    fn wait_for_end(&self, id: &str) -> Value {
        wait_until("the end", || self.find(id)["state"] == "ended");
        self.find(id)
    }

    fn screen(&self, id: &str) -> String {
        let Watched {
            display, viewer, ..
        } = self.watch(id);
        display.page(&viewer).unwrap();
        let mut drawing = Vec::new();
        while let Some(ToSend::Output(piece)) = viewer.next().now_or_never() {
            drawing.extend_from_slice(&piece);
        }
        String::from_utf8_lossy(&drawing).into_owned()
    }

    fn records(&self) -> Vec<Record> {
        let read = |conn: &mut Connection| db::list(conn);
        self.terminals.db.call_blocking(read).unwrap()
    }

    fn reason_kept(&self, id: &str) -> Option<EndReason> {
        let mut records = self.records().into_iter();
        records.find(|record| record.id == id).unwrap().end_reason
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.terminals.log.path()).unwrap_or_default()
    }

    fn events(&self) -> Vec<Value> {
        events_of(&self.terminals.bus)
    }

    fn busy_told(&self) -> Vec<Value> {
        let events = self.events().into_iter();
        let patches = events.filter(|event| event["type"] == PATCH);
        let data = patches.map(|mut event| event["data"].take());
        data.filter(|data| data.get("busy").is_some()).collect()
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

fn events_of(bus: &Bus) -> Vec<Value> {
    let mut events = bus.subscribe(0, None);
    let mut all = Vec::new();
    while let Some(Some(event)) = events.next().now_or_never() {
        all.push(json!(*event));
    }
    all.retain(|event| event["type"] != "hello");
    all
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

fn program(pid: u32, name: &str) -> Program {
    let name = name.to_string();
    Program { pid, name }
}

fn shown(view: &TerminalView) -> Value {
    json!(view)
}

fn busy_with(programs: &[&str]) -> Vec<String> {
    programs.iter().map(|name| name.to_string()).collect()
}

#[test]
fn a_terminal_is_renamed_and_pinned() {
    let hub = Hub::new();
    for caller in [Caller::Here, elsewhere(None)] {
        let id = hub.create_as(&caller).unwrap().0.id;
        let owner = hub.find(&id)["owner"].clone();
        let changed = |changed: Result<TerminalView, TerminalError>| {
            let changed = shown(&changed.unwrap());
            assert_eq!(changed["owner"], owner);
            assert_eq!(hub.find(&id), changed);
            changed
        };
        let longest = "字".repeat(200);
        let renamed = changed(hub.terminals.rename(&id, &longest));
        assert_eq!(renamed["name"], json!(longest));
        assert_eq!(changed(hub.terminals.rename(&id, "dev"))["name"], "dev");
        let pin = |pinned| changed(hub.terminals.set_pinned(&id, pinned))["pinnedAt"].clone();
        let pinned_at = pin(true);
        assert_eq!(pinned_at, hub.clock.now());
        hub.clock.advance(5);
        assert_eq!(pin(true), pinned_at);
        assert_eq!(pin(false), Value::Null);
    }
    let gone = hub.terminals.rename("nope", "x");
    assert!(matches!(gone, Err(TerminalError::NotFound)));
}

#[test]
fn a_terminal_that_cannot_start_leaves_nothing() {
    let hub = Hub::new();
    let here = hub.dir.path().to_str().unwrap();
    let gone = hub.dir.path().join("gone");
    let create = |shell: &str, cwd: &str| {
        let made = hub.terminals.create(shell, cwd, &Caller::Here);
        made.err().unwrap()
    };
    for cwd in [gone.to_str().unwrap(), "work", ""] {
        let refused = create("powershell", cwd);
        assert!(matches!(refused, TerminalError::FolderNotFound), "{cwd}");
    }
    let refused = create("powershell.exe -c x", here);
    assert!(matches!(refused, TerminalError::ShellNotFound));
    hub.pty.fail_open(Some("no room".to_string()));
    let failed = create("powershell", here);
    assert!(matches!(failed, TerminalError::StartFailed(why) if why == "no room"));

    assert!(hub.terminals.views().is_empty());
    let last = hub.terminals.options().unwrap().last;
    assert_eq!((last.shell, last.folders), (None, Vec::new()));
    assert!(hub.log().contains("no room"), "{}", hub.log());
}

#[test]
fn a_terminal_that_cannot_be_kept_is_ended() {
    let hub = Hub::new();
    let drop = |conn: &mut Connection| conn.execute_batch("DROP TABLE terminals");
    hub.terminals.db.call_blocking(drop).unwrap();
    let refused = hub.create_as(&Caller::Here);
    assert!(matches!(refused, Err(TerminalError::Internal(_))));
    assert_eq!(hub.pty.opened()[0].ends(), 1);
    assert!(hub.terminals.views().is_empty());
}

#[test]
fn what_a_shell_asks_the_screen_is_answered() {
    let hub = Hub::new();
    let id = hub.create();
    let shell = &hub.pty.opened()[0];
    shell.print(b"secret\x1b[6n");
    wait_until("the answer", || shell.written() == b"\x1b[1;7R");
    let screen = hub.screen(&id);
    assert!(screen.contains("secret"), "{screen:?}");
    assert!(!hub.log().contains("secret"), "{}", hub.log());
}

#[test]
fn a_shell_that_takes_no_input_still_shows_its_output() {
    let hub = Hub::new();
    let id = hub.create();
    let shell = &hub.pty.opened()[0];
    shell.hold_writes(true);
    shell.print(b"\x1b[6n");
    shell.print(b"later");
    wait_until("the output", || hub.screen(&id).contains("later"));
    assert_eq!(shell.written(), b"");
}

#[test]
fn a_shell_that_exits_ends_what_it_left() {
    let hub = Hub::new();
    let id = hub.create();
    let shell = &hub.pty.opened()[0];
    shell.set_programs(vec![program(7, "server.exe")]);
    shell.exit();
    let ended = hub.wait_for_end(&id);
    assert_eq!(shell.ends(), 1);
    assert_eq!(ended["endReason"], "exit");
    assert_eq!(ended["busy"], false);
    assert_eq!(ended["owner"], Value::Null);
    wait_until("the reason in the database", || {
        hub.reason_kept(&id) == Some(EndReason::Exit)
    });
    let refused = hub.terminals.take_over(&id, &Caller::Here);
    assert!(matches!(refused, Err(TerminalError::HasEnded)));
}

struct Changed<F>(FakePtyHost, F);

impl<F: Fn(Opened) -> Opened + Send + Sync> PtyHost for Changed<F> {
    fn shells(&self) -> Vec<ShellInfo> {
        self.0.shells()
    }

    fn open(&self, o: &Open) -> io::Result<Opened> {
        self.0.open(o).map(&self.1)
    }
}

struct Broken;

impl io::Read for Broken {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("cut off"))
    }
}

#[test]
fn a_shell_whose_output_cannot_be_read_is_ended() {
    let hub = Hub::changing(|opened| Opened {
        reader: Box::new(Broken),
        ..opened
    });
    let id = hub.create();
    assert_eq!(hub.wait_for_end(&id)["endReason"], "exit");
    assert_eq!(hub.pty.opened()[0].ends(), 1);
    assert!(hub.log().contains("cut off"), "{}", hub.log());
}

#[test]
fn an_ended_terminal_starts_again() {
    let hub = Hub::new();
    let [work, other] = ["work", "other"].map(|name| hub.dir.path().join(name));
    for folder in [&work, &other] {
        std::fs::create_dir(folder).unwrap();
    }
    let create = |cwd: &Path| {
        let cwd = cwd.to_str().unwrap();
        let made = hub.terminals.create("powershell", cwd, &Caller::Here);
        made.unwrap().0.id
    };
    let id = create(&work);
    hub.terminals.rename(&id, "dev").unwrap();
    hub.terminals.set_pinned(&id, true).unwrap();
    let start = || hub.terminals.start(&id, &Caller::Here);
    let refused = start().err().unwrap();
    assert!(matches!(refused, TerminalError::AlreadyRunning));
    create(&other);
    let shell = &hub.pty.opened()[0];
    shell.print(b"before");
    wait_until("the output", || hub.screen(&id).contains("before"));
    shell.exit();
    let ended = hub.wait_for_end(&id);

    std::fs::remove_dir(&work).unwrap();
    let refused = start().err().unwrap();
    assert!(matches!(refused, TerminalError::FolderNotFound));
    std::fs::create_dir(&work).unwrap();
    hub.pty.fail_open(Some("no room".to_string()));
    let failed = start().err().unwrap();
    assert!(matches!(failed, TerminalError::StartFailed(why) if why == "no room"));
    assert_eq!(hub.find(&id), ended);
    hub.pty.fail_open(None);

    let answers = thread::scope(|scope| {
        let both = [scope.spawn(start), scope.spawn(start)];
        both.map(|asked| asked.join().unwrap())
    });
    let (won, lost): (Vec<_>, Vec<_>) = answers.into_iter().partition(Result::is_ok);
    assert_eq!((won.len(), lost.len()), (1, 1));
    assert!(matches!(lost[0], Err(TerminalError::AlreadyRunning)));
    let again = shown(&won[0].as_ref().ok().unwrap().0);
    let mut expected = ended;
    expected["state"] = json!("running");
    expected["endReason"] = Value::Null;
    expected["owner"] = json!("self");
    assert_eq!(again, expected);
    assert_eq!(
        (&again["name"], &again["pinnedAt"]),
        (&json!("dev"), &json!(START))
    );
    assert_eq!(hub.pty.opened().len(), 3);
    assert_eq!(hub.reason_kept(&id), None);
    let folders = hub.terminals.options().unwrap().last.folders;
    assert_eq!(Path::new(&folders[0].path), work);
    let screen = hub.screen(&id);
    assert!(!screen.contains("before"), "{screen:?}");

    let gone = hub.terminals.start("nope", &Caller::Here);
    assert!(matches!(gone, Err(TerminalError::NotFound)));
}

#[test]
fn a_busy_terminal_is_asked_about_first() {
    let hub = Hub::new();
    let remove = |id: &str, force: bool| hub.terminals.remove(id, force);
    let idle = hub.create();
    remove(&idle, false).unwrap();
    assert_eq!(hub.pty.opened()[0].ends(), 1);
    assert!(hub.terminals.views().is_empty());
    let gone = remove(&idle, false);
    assert!(matches!(gone, Err(TerminalError::NotFound)));

    let busy = hub.create();
    let shell = &hub.pty.opened()[1];
    shell.set_programs(vec![program(7, "node.exe")]);
    let refused = remove(&busy, false).err().unwrap();
    assert!(matches!(refused, TerminalError::Busy(by) if by == busy_with(&["node.exe"])));
    assert_eq!(shell.ends(), 0);
    assert_eq!(hub.find(&busy)["state"], "running");
    remove(&busy, true).unwrap();
    assert_eq!(shell.ends(), 1);

    let ended = hub.create();
    hub.pty.opened()[2].exit();
    hub.wait_for_end(&ended);
    remove(&ended, false).unwrap();

    let others = hub.create_as(&elsewhere(None)).unwrap().0.id;
    remove(&others, false).unwrap();
    assert!(hub.terminals.views().is_empty());
    assert!(hub.records().is_empty());
}

#[test]
fn a_terminal_that_cannot_end_stays() {
    let hub = Hub::new();
    let id = hub.create();
    let before = hub.find(&id);
    let shell = &hub.pty.opened()[0];
    let programs = ["node.exe", "python.exe"];
    shell.set_programs(vec![program(7, programs[0]), program(8, programs[1])]);
    shell.refuse_to_end(true);
    let is_refused = || {
        let refused = hub.terminals.remove(&id, true).err().unwrap();
        assert!(matches!(refused, TerminalError::EndFailed(left) if left == busy_with(&programs)));
    };
    is_refused();
    assert_eq!(hub.find(&id), before);

    shell.exit();
    let ended = hub.wait_for_end(&id);
    assert_eq!(ended["endReason"], "exit");
    let refused = hub.terminals.remove(&id, false).err().unwrap();
    assert!(matches!(refused, TerminalError::Busy(by) if by == busy_with(&programs)));
    is_refused();
    assert_eq!(hub.find(&id), ended);

    hub.terminals.start(&id, &Caller::Here).unwrap();
    is_refused();

    shell.refuse_to_end(false);
    hub.terminals.remove(&id, true).unwrap();
    assert!(hub.terminals.views().is_empty());
}

#[test]
fn a_shell_that_cannot_end_is_named() {
    let hub = Hub::new();
    let id = hub.create();
    hub.pty.opened()[0].refuse_to_end(true);
    let refused = hub.terminals.remove(&id, false).err().unwrap();
    assert!(matches!(refused, TerminalError::EndFailed(left) if left == busy_with(&["cmd"])));
}

struct Looked {
    pty: Arc<dyn Pty>,
    found: Mutex<std::str::Bytes<'static>>,
}

impl Pty for Looked {
    fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        self.pty.resize(cols, rows)
    }

    fn programs(&self) -> io::Result<Vec<Program>> {
        let is_busy = lock(&self.found).next() == Some(b'1');
        Ok(is_busy
            .then(|| program(7, "node.exe"))
            .into_iter()
            .collect())
    }

    fn end(&self) -> io::Result<()> {
        self.pty.end()
    }

    fn wait(&self) -> io::Result<()> {
        self.pty.wait()
    }
}

#[test]
fn busy_changes_after_two_looks_the_same() {
    for (found, told) in [("0101010", &[][..]), ("0110101111", &[true, false])] {
        let hub = Hub::changing(move |opened| Opened {
            pty: Arc::new(Looked {
                pty: opened.pty,
                found: Mutex::new(found.bytes()),
            }),
            ..opened
        });
        let id = hub.create();
        for _ in 0..found.len() + 2 {
            hub.terminals.look_at_programs();
        }
        let told = told.iter().map(|busy| json!({ "id": id, "busy": busy }));
        assert_eq!(hub.busy_told(), told.collect::<Vec<_>>());
        assert_eq!(hub.find(&id)["busy"], false);
    }
}

#[test]
fn a_busy_terminal_says_so_until_it_ends() {
    let hub = Hub::new();
    let id = hub.create();
    let shell = &hub.pty.opened()[0];
    shell.set_programs(vec![program(7, "node.exe")]);
    let look_twice = || (0..2).for_each(|_| hub.terminals.look_at_programs());
    look_twice();
    assert_eq!(hub.find(&id)["busy"], true);
    shell.exit();
    assert_eq!(hub.wait_for_end(&id)["busy"], false);
    hub.create();
    look_twice();
    assert_eq!(hub.busy_told(), [json!({ "id": id, "busy": true })]);
}

#[test]
fn every_change_is_told() {
    let hub = Hub::new();
    let id = hub.create();
    for _ in 0..2 {
        hub.terminals.rename(&id, "dev").unwrap();
    }
    for _ in 0..2 {
        hub.terminals.set_pinned(&id, true).unwrap();
    }
    hub.terminals.take_over(&id, &Caller::Here).unwrap();
    let taken = hub.terminals.take_over(&id, &elsewhere(None)).unwrap().0;
    hub.pty.opened()[0].exit();
    let ended = hub.wait_for_end(&id);
    wait_until("the end to be told", || hub.events().len() == 5);
    let started = hub.terminals.start(&id, &Caller::Here).unwrap().0;
    hub.terminals.remove(&id, false).unwrap();

    let events = hub.events();
    assert!(events.iter().all(|event| event["session"].is_null()));
    let kinds: Vec<_> = events.iter().map(|e| e["type"].as_str().unwrap()).collect();
    let mut expected = vec!["terminal.updated"; 7];
    expected[0] = "terminal.added";
    expected[6] = "terminal.removed";
    assert_eq!(kinds, expected);
    let data: Vec<_> = events.iter().map(|event| &event["data"]).collect();
    assert_eq!(data[0]["id"], json!(id));
    assert_eq!(data[1]["name"], "dev");
    assert_eq!(data[2]["pinnedAt"], START);
    assert_eq!(data[3], &shown(&taken));
    assert_eq!(data[4], &ended);
    assert_eq!(data[5], &shown(&started));
    assert_eq!(data[6], &json!({ "id": id }));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_of_the_folder_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let db = Db::new(open_partial(dir.path(), &migrations()).unwrap());
    let (env, _) = part_env(dir.path(), None, db, BaseHooks::default());
    let deps = Deps::for_test(&env).await;
    let loaded = Terminals::load(&env, deps, Hooks::default()).await;
    let terminals = loaded.unwrap();
    let made = terminals.create("cmd", work.to_str().unwrap(), &Caller::Here);
    let id = made.unwrap().0.id;
    let told = |kind: &str| {
        let events = events_of(&env.bus).into_iter();
        let mut patches = events.filter(|event| event["type"] == PATCH);
        patches.any(|event| {
            let data = &event["data"];
            data["folder"]["kind"] == kind
                && data["id"] == json!(id)
                && data.as_object().unwrap().len() == 2
        })
    };
    wait_until("the folder", || told("plain"));
    hub_folders::testing::init(&work);
    wait_until("the repo", || told("main"));
    assert_eq!(json!(terminals.views())[0]["folder"]["kind"], "main");
}

#[test]
fn the_one_who_started_it_owns_it() {
    let hub = Hub::new();
    let (terminal, launch) = hub.create_as(&Caller::Here).unwrap();
    assert_eq!(terminal.owner.as_deref(), Some("self"));
    assert!(launch.is_none());

    let (terminal, launch) = hub.create_as(&elsewhere(None)).unwrap();
    assert_eq!(terminal.owner, Some(launch.unwrap().label()));
    assert_eq!(hub.find(&terminal.id)["owner"], json!(terminal.owner));
}

#[test]
fn taking_over_changes_the_owner() {
    let hub = Hub::new();
    let id = hub.create();
    let by_a_hub = |launch: Option<Launch>| {
        let taken = hub.terminals.take_over(&id, &elsewhere(launch));
        let (terminal, launch) = taken.unwrap();
        let launch = launch.unwrap();
        assert_eq!(terminal.owner, Some(launch.label()));
        assert_eq!(hub.find(&id)["owner"], json!(launch.label()));
        launch
    };
    let first = by_a_hub(None);
    let again = by_a_hub(Some(first.clone()));
    assert_eq!(again.as_str(), first.as_str());
    let another = by_a_hub(Some(Launch::from_header("another")));
    assert_ne!(another.as_str(), first.as_str());

    let (terminal, launch) = hub.terminals.take_over(&id, &Caller::Here).unwrap();
    assert_eq!(terminal.owner.as_deref(), Some("self"));
    assert!(launch.is_none());
    let gone = hub.terminals.take_over("nope", &Caller::Here);
    assert!(matches!(gone, Err(TerminalError::NotFound)));
    assert_eq!(hub.pty.opened()[0].ends(), 0);
}

#[tokio::test]
async fn nothing_holds_the_database_once_the_terminals_have_stopped() {
    let hub = Hub::new();
    for _ in 0..5 {
        hub.create();
    }
    for _ in 0..200 {
        hub.terminals.shutdown().await;
        assert_eq!(Arc::strong_count(&hub.terminals), 1);
    }
    let views = json!(hub.terminals.views());
    let mut views = views.as_array().unwrap().iter();
    assert!(views.all(|view| view["endReason"] == "hub-stopped"));
}
