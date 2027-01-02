use hub_machines::testing::FakeUpdater;
use hub_platform::pty::FakePtyHost;

use super::*;
use crate::clock::SystemClock;
use crate::store;

type Stop = Mutex<Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>>;

const PARTS: [&str; 8] = [
    "folders",
    "machines",
    "plugins",
    "services",
    "sessions",
    "teams",
    "terminals",
    "transfers",
];

#[tokio::test]
async fn a_stop_ends_the_transfers_first_and_waits_for_every_part() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let conn = store::open(&data).unwrap();
    let config = ServerConfig {
        data_dir: data,
        web_dir: dir.path().join("web"),
        token: "test-token-0123456789".to_string(),
        clock: Arc::new(SystemClock),
        home: Some(dir.path().join("home")),
        search_path: Some(OsString::new()),
        hooks: TestHooks::default(),
        proxy_origins: Vec::new(),
        askpass_exe: PathBuf::new(),
        updater: Arc::new(FakeUpdater::default()),
        pty: Arc::new(FakePtyHost::default()),
        computer_name: "TEST-PC".to_string(),
        licenses: "",
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut server = serve(listener, conn, config).await.unwrap();
    let told: Arc<Mutex<Vec<(&str, &str)>>> = Arc::default();
    let slow_stop = |part: &'static str| -> Stop {
        let told = told.clone();
        Mutex::new(Box::new(move || {
            Box::pin(async move {
                told.lock().unwrap().push((part, "stops"));
                for _ in 0..100 {
                    tokio::task::yield_now().await;
                }
                told.lock().unwrap().push((part, "stopped"));
            })
        }))
    };
    server.stop_folders = slow_stop("folders");
    server.stop_machines = slow_stop("machines");
    server.stop_plugins = slow_stop("plugins");
    server.stop_services = slow_stop("services");
    server.stop_sessions = slow_stop("sessions");
    server.stop_teams = slow_stop("teams");
    server.stop_terminals = slow_stop("terminals");
    server.stop_transfers = slow_stop("transfers");
    let mut closing = server.closing.subscribe();
    let told_at_closing = tokio::spawn({
        let told = told.clone();
        async move {
            closing.wait_for(|closing| *closing).await.unwrap();
            told.lock().unwrap().clone()
        }
    });

    server.stop().await.unwrap();
    let transfers_are_over = [("transfers", "stops"), ("transfers", "stopped")];
    assert!(
        told_at_closing
            .await
            .unwrap()
            .starts_with(&transfers_are_over)
    );
    let told = told.lock().unwrap().clone();
    assert_eq!(told[..2], transfers_are_over);
    let stopped = told.iter().filter(|(_, what)| *what == "stopped");
    let mut stopped: Vec<&str> = stopped.map(|(part, _)| *part).collect();
    stopped.sort_unstable();
    assert_eq!(stopped, PARTS);
}

#[test]
fn the_sessions_ask_the_updater_whether_it_installs() {
    let updater = Arc::new(FakeUpdater::default());
    let installing = installing_by(&(updater.clone() as Arc<dyn Updater>));
    assert!(!installing());
    updater.set_installing(true);
    assert!(installing());
}
