//! The rules of the sign-in service, with a fake kind whose sign-ins the test plays: no CLI
//! runs, and the time is Tokio's paused one.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use hub_agent_base::Status;
use hub_agent_base::quota::{BoxFuture, QuotaReader};
use hub_agent_base::session::{SessionDriver, UNSUPPORTED};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::oneshot;

use super::*;

const URL: &str = "https://example.com/authorize?state=1";

/// The CLI's side of one sign-in of [`FakeKind`].
struct Played {
    io: SignInIo,
    end: oneshot::Sender<Result<(), SignInError>>,
}

impl Played {
    fn step(&self, step: SignInStep) {
        self.io.steps.send(step).unwrap();
    }

    fn link(&self) {
        self.step(SignInStep::PasteCode { url: URL.into() });
    }
}

struct FakeKind {
    started: mpsc::UnboundedSender<Played>,
    calls: AtomicUsize,
    /// How often the kept sign-in state was to be forgotten.
    changed: AtomicUsize,
}

impl AgentKind for FakeKind {
    fn kind(&self) -> &'static str {
        "fake"
    }
    fn kind_name(&self) -> &'static str {
        "Fake"
    }
    fn executable(&self) -> &'static str {
        "fake"
    }
    fn custom_dir(&self) -> Option<&'static str> {
        None
    }
    fn default_dir(&self, home: &Path) -> PathBuf {
        home.join(".fake")
    }
    fn prompt_file(&self) -> hub_agent_base::PromptFile {
        hub_agent_base::PromptFile {
            name: "PROMPT.md",
            instead: None,
            max_bytes: None,
        }
    }
    fn variables_file(&self) -> Option<hub_agent_base::VariablesFile> {
        None
    }
    fn candidate_dirs(&self, _home: &Path) -> Vec<PathBuf> {
        Vec::new()
    }
    fn signed_in(&self, _env: &AgentEnv, _dir: Option<&Path>) -> bool {
        false
    }
    fn sign_in_changed(&self, _env: &AgentEnv) {
        self.changed.fetch_add(1, Ordering::SeqCst);
    }
    fn hint(&self, _status: Status, _dir_path: &Path, _is_default: bool) -> Option<String> {
        None
    }
    fn sessions(&self) -> &dyn SessionDriver {
        &UNSUPPORTED
    }
    fn plugins(&self) -> &dyn hub_agent_base::plugins::PluginDriver {
        &hub_agent_base::plugins::UNSUPPORTED
    }
    fn quota(&self) -> Option<&dyn QuotaReader> {
        None
    }
    fn sign_in<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        io: SignInIo,
    ) -> BoxFuture<'a, Result<(), SignInError>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            let (end, ended) = oneshot::channel();
            self.started.send(Played { io, end }).ok().unwrap();
            ended.await.unwrap()
        })
    }
}

struct Rig {
    dir: TempDir,
    sign_ins: SignIns,
    kind: &'static FakeKind,
    started: mpsc::UnboundedReceiver<Played>,
    /// The agent of each success told, with what the service showed at that moment.
    told: Arc<Mutex<Vec<(String, SignInState)>>>,
}

impl Rig {
    fn new() -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let (tx, started) = mpsc::unbounded_channel();
        let kind: &'static FakeKind = Box::leak(Box::new(FakeKind {
            started: tx,
            calls: AtomicUsize::new(0),
            changed: AtomicUsize::new(0),
        }));
        let told: Arc<Mutex<Vec<(String, SignInState)>>> = Arc::default();
        let sign_ins = SignIns(Arc::new_cyclic(|weak: &Weak<Inner>| {
            let (weak, told) = (weak.clone(), told.clone());
            Inner {
                log: Log::new(dir.path()),
                settings: Settings {
                    limit: LIMIT,
                    keep: KEEP,
                    on_success: Arc::new(move |agent_id: &str| {
                        let shown = SignIns(weak.upgrade().unwrap()).list();
                        let state = shown.iter().find(|s| s.agent_id == agent_id).unwrap().state;
                        told.lock().unwrap().push((agent_id.to_string(), state));
                    }),
                },
                held: Mutex::default(),
            }
        }));
        Rig {
            dir,
            sign_ins,
            kind,
            started,
            told,
        }
    }

    fn start(&self, agent_id: &str) -> SignInView {
        let account = Account {
            agent_id: agent_id.to_string(),
            kind: self.kind,
            env: AgentEnv {
                home: self.dir.path().to_path_buf(),
                search_path: None,
            },
            dir: None,
        };
        self.sign_ins.start(account).unwrap()
    }

    /// Starts one and gets it to `paste_code`.
    async fn waiting(&mut self, agent_id: &str) -> (String, Played) {
        let attempt = self.start(agent_id).attempt;
        let played = self.started.recv().await.unwrap();
        played.link();
        settle().await;
        assert_eq!(self.shown(agent_id)["state"], "paste_code");
        (attempt, played)
    }

    fn send(&self, agent_id: &str, attempt: &str) -> Result<(), Changed> {
        self.sign_ins
            .send_code(agent_id, attempt, "a-code".to_string())
    }

    /// The agent's sign-in as the API shows it; `null` without one.
    fn shown(&self, agent_id: &str) -> Value {
        let views = self.sign_ins.list();
        let view = views.iter().find(|s| s.agent_id == agent_id);
        serde_json::to_value(view).unwrap()
    }

    fn log_lines(&self) -> Vec<String> {
        let log = std::fs::read_to_string(Log::new(self.dir.path()).path()).unwrap_or_default();
        log.lines()
            .map(|l| l.split_once(' ').unwrap().1.to_string())
            .collect()
    }
}

/// Lets the sign-ins take everything sent so far: with the time paused, a sleep ends only once
/// no task has anything left to do.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(1)).await;
}

#[test]
fn the_limits() {
    assert_eq!(LIMIT, Duration::from_secs(900));
    assert_eq!(KEEP, Duration::from_secs(600));
}

#[tokio::test(start_paused = true)]
async fn checking_hides_the_link() {
    let mut rig = Rig::new();
    let (attempt, mut played) = rig.waiting("A").await;
    let shown = |state: &str, url: Option<&str>, incomplete: bool| {
        json!({"agentId": "A", "attempt": attempt, "state": state, "url": url,
               "code": null, "incomplete": incomplete, "reason": null})
    };
    assert_eq!(rig.shown("A"), shown("paste_code", Some(URL), false));

    rig.send("A", &attempt).unwrap();
    assert_eq!(rig.shown("A"), shown("checking", None, false));
    assert_eq!(played.io.codes.recv().await.unwrap(), "a-code");

    played.step(SignInStep::IncompleteCode);
    settle().await;
    assert_eq!(rig.shown("A"), shown("paste_code", Some(URL), true));

    rig.send("A", &attempt).unwrap();
    assert_eq!(rig.shown("A"), shown("checking", None, false));
    played.end.send(Ok(())).unwrap();
    settle().await;
    assert_eq!(rig.shown("A"), shown("succeeded", None, false));
    assert_eq!(
        *rig.told.lock().unwrap(),
        [("A".to_string(), SignInState::Succeeded)]
    );
    assert_eq!(rig.kind.changed.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn each_error_has_its_reason() {
    let mut rig = Rig::new();
    let cases = [
        (
            SignInError::CodeRejected,
            "code_not_accepted",
            "code_rejected",
        ),
        (SignInError::Refused, "code_not_accepted", "refused"),
        (SignInError::NoLink, "no_link", "no_link"),
        (SignInError::CliNotFound, "stopped", "no_cli"),
        (SignInError::Start, "stopped", "start"),
        (SignInError::Ended { code: None }, "stopped", "ended"),
        (SignInError::Ended { code: Some(3) }, "stopped", "ended 3"),
    ];
    let mut lines = Vec::new();
    for (error, reason, word) in cases {
        let (attempt, played) = rig.waiting("A").await;
        assert_eq!(rig.shown("A")["reason"], Value::Null);
        played.end.send(Err(error)).unwrap();
        settle().await;
        assert_eq!(
            rig.shown("A"),
            json!({"agentId": "A", "attempt": attempt, "state": "failed", "url": null,
                   "code": null, "incomplete": false, "reason": reason}),
            "{error:?}"
        );
        lines.push("INFO sign-in A started".to_string());
        lines.push(format!("INFO sign-in A failed: {word}"));
    }
    assert_eq!(rig.log_lines(), lines);
    assert!(rig.told.lock().unwrap().is_empty());
    assert_eq!(rig.kind.changed.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn two_starts_at_once_are_one() {
    let mut rig = Rig::new();
    let first = rig.start("A");
    let second = rig.start("A");
    assert_eq!(first.attempt, second.attempt);
    settle().await;
    assert_eq!(rig.kind.calls.load(Ordering::SeqCst), 1);

    // Another agent has one of its own.
    let other = rig.start("B");
    assert_ne!(other.attempt, first.attempt);
    settle().await;
    assert_eq!(rig.kind.calls.load(Ordering::SeqCst), 2);
    assert_eq!(rig.sign_ins.list().len(), 2);
    rig.started.recv().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn starting_again_replaces_the_result() {
    let mut rig = Rig::new();
    let (first, played) = rig.waiting("A").await;
    played.end.send(Err(SignInError::NoLink)).unwrap();
    settle().await;
    assert_eq!(rig.shown("A")["state"], "failed");

    let second = rig.start("A").attempt;
    assert_ne!(first, second);
    assert_eq!(rig.sign_ins.list().len(), 1);
    assert_eq!(
        rig.shown("A"),
        json!({"agentId": "A", "attempt": second, "state": "starting", "url": null,
               "code": null, "incomplete": false, "reason": null})
    );
}

#[tokio::test(start_paused = true)]
async fn a_code_only_for_the_one_waiting() {
    let mut rig = Rig::new();
    assert_eq!(rig.send("A", "x"), Err(Changed));

    let attempt = rig.start("A").attempt;
    assert_eq!(rig.send("A", &attempt), Err(Changed), "starting");
    let mut played = rig.started.recv().await.unwrap();
    played.link();
    settle().await;
    assert_eq!(rig.send("A", "another"), Err(Changed));
    assert_eq!(rig.shown("A")["state"], "paste_code");
    assert_eq!(rig.send("A", &attempt), Ok(()));
    assert_eq!(rig.send("A", &attempt), Err(Changed), "checking");
    assert_eq!(played.io.codes.recv().await.unwrap(), "a-code");
    assert!(played.io.codes.try_recv().is_err());
    played.end.send(Ok(())).unwrap();
    settle().await;
    assert_eq!(rig.send("A", &attempt), Err(Changed), "over");

    let attempt = rig.start("B").attempt;
    let played = rig.started.recv().await.unwrap();
    played.step(SignInStep::EnterCode {
        url: URL.into(),
        code: "ABCD".into(),
    });
    settle().await;
    assert_eq!(
        rig.shown("B"),
        json!({"agentId": "B", "attempt": attempt, "state": "enter_code", "url": URL,
               "code": "ABCD", "incomplete": false, "reason": null})
    );
    assert_eq!(rig.send("B", &attempt), Err(Changed), "enter_code");
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_one_stays_cancelled() {
    let mut rig = Rig::new();
    let (attempt, played) = rig.waiting("A").await;
    rig.sign_ins.cancel("A", "another");
    assert_eq!(rig.shown("A")["state"], "paste_code");

    // It succeeds in the same moment: whichever comes first is what happened.
    rig.sign_ins.cancel("A", &attempt);
    let _ = played.end.send(Ok(()));
    settle().await;
    assert_eq!(rig.shown("A")["state"], "cancelled");
    assert!(rig.told.lock().unwrap().is_empty());

    let (attempt, played) = rig.waiting("A").await;
    played.end.send(Ok(())).unwrap();
    settle().await;
    rig.sign_ins.cancel("A", &attempt);
    assert_eq!(rig.shown("A")["state"], "succeeded");
}

#[tokio::test(start_paused = true)]
async fn it_times_out_and_is_forgotten() {
    let mut rig = Rig::new();
    let (_, played) = rig.waiting("A").await;
    tokio::time::sleep(LIMIT - Duration::from_secs(1)).await;
    assert_eq!(rig.shown("A")["state"], "paste_code");
    assert!(!played.end.is_closed());
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(rig.shown("A")["state"], "timed_out");
    assert_eq!(rig.shown("A")["url"], Value::Null);
    assert!(played.end.is_closed(), "the sign-in was not dropped");

    tokio::time::sleep(KEEP - Duration::from_secs(1)).await;
    assert_eq!(rig.shown("A")["state"], "timed_out");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(rig.shown("A"), Value::Null);
}

#[tokio::test(start_paused = true)]
async fn forgetting_and_stopping_drop_them() {
    let mut rig = Rig::new();
    let (_, gone) = rig.waiting("A").await;
    let (_, stopped) = rig.waiting("B").await;
    rig.sign_ins.forget("A");
    assert_eq!(rig.shown("A"), Value::Null);
    settle().await;
    assert!(gone.end.is_closed());
    assert!(!stopped.end.is_closed());

    rig.sign_ins.shutdown().await;
    assert!(stopped.end.is_closed());
    assert!(rig.sign_ins.list().is_empty());
    let account = Account {
        agent_id: "A".to_string(),
        kind: rig.kind,
        env: AgentEnv {
            home: rig.dir.path().to_path_buf(),
            search_path: None,
        },
        dir: None,
    };
    assert!(rig.sign_ins.start(account).is_err());
    assert_eq!(rig.kind.calls.load(Ordering::SeqCst), 2);
}
