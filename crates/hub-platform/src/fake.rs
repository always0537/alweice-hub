//! In-memory implementation for tests of `hub-core` and `hub-cli`.

use std::collections::HashMap;
use std::future::Future;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use tokio::sync::Notify;

use crate::common::{
    add_entry, find_in_dirs, fits_path_entry, port_from_argv, remove_entry, trimmed_dir,
};
use crate::{
    Autostart, AutostartItem, AutostartState, Linger, Net, PathEnv, Paths, Platform, PlatformError,
    Processes, Result, Session, Signals,
};

const FIRST_FAKE_PID: u32 = 100_000;

/// The fake `terminate_self` panics with this message instead of ending the test process.
pub const TERMINATE_SELF_PANIC: &str = "fake terminate_self";

#[derive(Default)]
struct State {
    home: PathBuf,
    data_dir: Option<PathBuf>,
    autostart_unavailable: bool,
    npm_entry: Option<Vec<String>>,
    desktop_entry: Option<Vec<String>>,
    processes: HashMap<u32, (PathBuf, SystemTime)>,
    killed: Vec<u32>,
    spawned: Vec<(PathBuf, Vec<String>)>,
    next_pid: u32,
    path_dirs: Vec<PathBuf>,
    interactive_desktop: bool,
    linger: Option<bool>,
    stop_signaled: bool,
    exe_names: Option<(&'static str, &'static str)>,
    light_taskbar: bool,
    user_path: String,
    on_spawn: Option<SpawnHook>,
}

/// Called after `spawn_detached` with the new pid, the executable and the arguments.
type SpawnHook = Arc<dyn Fn(u32, &Path, &[String]) + Send + Sync>;

impl State {
    fn entry(&mut self, item: AutostartItem) -> &mut Option<Vec<String>> {
        match item {
            AutostartItem::Npm => &mut self.npm_entry,
            AutostartItem::Desktop => &mut self.desktop_entry,
        }
    }
}

#[derive(Default)]
struct Inner {
    state: Mutex<State>,
    stop: Notify,
}

/// Shared fake OS state; clones share the same state.
#[derive(Default, Clone)]
pub struct FakeState {
    inner: Arc<Inner>,
}

impl FakeState {
    pub fn new(home: PathBuf) -> FakeState {
        let state = FakeState::default();
        state.lock().home = home;
        state
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A panicking test must not poison the state for the assertions that follow.
        self.inner
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn with_data_dir(self, dir: PathBuf) -> FakeState {
        self.lock().data_dir = Some(dir);
        self
    }

    /// `false`: `query` returns `Unavailable`, `register`/`unregister` return `Unsupported`.
    pub fn set_autostart_available(&self, available: bool) {
        self.lock().autostart_unavailable = !available;
    }

    /// The argv currently registered for `item`.
    pub fn autostart_entry(&self, item: AutostartItem) -> Option<Vec<String>> {
        self.lock().entry(item).clone()
    }

    pub fn add_process(&self, pid: u32, exe: PathBuf, start_time: SystemTime) {
        self.lock().processes.insert(pid, (exe, start_time));
    }

    /// Every pid `kill_force` was called with.
    pub fn killed(&self) -> Vec<u32> {
        self.lock().killed.clone()
    }

    /// Every `spawn_detached` call.
    pub fn spawned(&self) -> Vec<(PathBuf, Vec<String>)> {
        self.lock().spawned.clone()
    }

    /// The directories `find_other_cli` searches for `cli_exe_name()`.
    pub fn set_path_dirs(&self, dirs: Vec<PathBuf>) {
        self.lock().path_dirs = dirs;
    }

    pub fn set_interactive_desktop(&self, yes: bool) {
        self.lock().interactive_desktop = yes;
    }

    pub fn set_linger(&self, v: Option<bool>) {
        self.lock().linger = v;
    }

    /// Completes `wait_for_stop_signal`, including calls made after this one.
    pub fn trigger_stop_signal(&self) {
        self.lock().stop_signaled = true;
        self.inner.stop.notify_waiters();
    }

    pub fn set_exe_names(&self, cli: &'static str, background: &'static str) {
        self.lock().exe_names = Some((cli, background));
    }

    /// What `TrayTheme::is_light_taskbar` returns; may change while a test runs.
    pub fn set_light_taskbar(&self, light: bool) {
        self.lock().light_taskbar = light;
    }

    /// Runs `hook` after every later `spawn_detached`, e.g. to act as the started program would.
    pub fn on_spawn(&self, hook: impl Fn(u32, &Path, &[String]) + Send + Sync + 'static) {
        self.lock().on_spawn = Some(Arc::new(hook));
    }

    /// The process exits.
    pub fn remove_process(&self, pid: u32) {
        self.lock().processes.remove(&pid);
    }

    /// The user's own PATH value (`;`-separated) that `add_user_path`/`remove_user_path` change.
    pub fn user_path(&self) -> String {
        self.lock().user_path.clone()
    }

    pub fn set_user_path(&self, value: &str) {
        self.lock().user_path = value.to_string();
    }

    fn exe_names(&self) -> (&'static str, &'static str) {
        self.lock()
            .exe_names
            .unwrap_or(("alweice-hub", "alweice-hubw"))
    }
}

struct Fake(FakeState);

impl Autostart for Fake {
    fn query(&self, item: AutostartItem) -> Result<AutostartState> {
        let mut state = self.0.lock();
        if state.autostart_unavailable {
            return Ok(AutostartState::Unavailable);
        }
        Ok(match state.entry(item) {
            Some(argv) => AutostartState::Registered {
                port: port_from_argv(argv),
                argv: argv.clone(),
            },
            None => AutostartState::NotRegistered,
        })
    }

    fn register(&self, item: AutostartItem, argv: &[String]) -> Result<()> {
        let mut state = self.0.lock();
        if state.autostart_unavailable {
            return Err(PlatformError::Unsupported);
        }
        *state.entry(item) = Some(argv.to_vec());
        Ok(())
    }

    fn unregister(&self, item: AutostartItem) -> Result<()> {
        let mut state = self.0.lock();
        if state.autostart_unavailable {
            return Err(PlatformError::Unsupported);
        }
        *state.entry(item) = None;
        Ok(())
    }

    fn mechanism(&self) -> &'static str {
        "fake"
    }
}

impl Paths for Fake {
    fn home(&self) -> Result<PathBuf> {
        Ok(self.0.lock().home.clone())
    }

    fn cli_exe_name(&self) -> &'static str {
        self.0.exe_names().0
    }

    fn background_exe_name(&self) -> &'static str {
        self.0.exe_names().1
    }
}

impl Processes for Fake {
    fn is_alive(&self, pid: u32) -> bool {
        self.0.lock().processes.contains_key(&pid)
    }

    fn start_time(&self, pid: u32) -> Option<SystemTime> {
        self.0.lock().processes.get(&pid).map(|(_, t)| *t)
    }

    fn exe_path(&self, pid: u32) -> Option<PathBuf> {
        self.0
            .lock()
            .processes
            .get(&pid)
            .map(|(exe, _)| exe.clone())
    }

    fn exe_paths(&self) -> Vec<PathBuf> {
        self.0
            .lock()
            .processes
            .values()
            .map(|(exe, _)| exe.clone())
            .collect()
    }

    fn kill_force(&self, pid: u32) -> Result<()> {
        let mut state = self.0.lock();
        state.killed.push(pid);
        state.processes.remove(&pid);
        Ok(())
    }

    fn spawn_detached(&self, exe: &Path, args: &[String]) -> Result<u32> {
        let (pid, hook) = {
            let mut state = self.0.lock();
            let pid = FIRST_FAKE_PID + state.next_pid;
            state.next_pid += 1;
            state.spawned.push((exe.to_path_buf(), args.to_vec()));
            state
                .processes
                .insert(pid, (exe.to_path_buf(), SystemTime::now()));
            (pid, state.on_spawn.clone())
        };
        // Outside the lock, so the hook may change the state.
        if let Some(hook) = hook {
            hook(pid, exe, args);
        }
        Ok(pid)
    }

    fn terminate_self(&self) -> ! {
        panic!("{TERMINATE_SELF_PANIC}")
    }
}

impl Signals for Fake {
    fn wait_for_stop_signal(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            loop {
                let notified = self.0.inner.stop.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if self.0.lock().stop_signaled {
                    return;
                }
                notified.await;
            }
        })
    }
}

fn path_entry(dir: &Path) -> Result<String> {
    let dir = dir.to_string_lossy().into_owned();
    if fits_path_entry(&dir) {
        Ok(dir)
    } else {
        Err(PlatformError::Failed(format!(
            "cannot store in PATH: {dir}"
        )))
    }
}

impl PathEnv for Fake {
    fn find_other_cli(&self, exclude_dirs: &[PathBuf]) -> Result<Option<PathBuf>> {
        let dirs = self.0.lock().path_dirs.clone();
        let name = self.cli_exe_name();
        Ok(find_in_dirs(dirs, &[name], exclude_dirs, |a, b| {
            trimmed_dir(a) == trimmed_dir(b)
        }))
    }

    fn add_user_path(&self, dir: &Path) -> Result<()> {
        let dir = path_entry(dir)?;
        let mut state = self.0.lock();
        if let Some(changed) = add_entry(&state.user_path, &dir) {
            state.user_path = changed;
        }
        Ok(())
    }

    fn remove_user_path(&self, dir: &Path) -> Result<()> {
        let dir = path_entry(dir)?;
        let mut state = self.0.lock();
        if let Some(changed) = remove_entry(&state.user_path, &dir) {
            state.user_path = changed;
        }
        Ok(())
    }
}

impl Session for Fake {
    fn has_interactive_desktop(&self) -> bool {
        self.0.lock().interactive_desktop
    }
}

impl Linger for Fake {
    fn lingering(&self) -> Option<bool> {
        self.0.lock().linger
    }
}

impl Net for Fake {
    /// The real connect of this OS, so a refused port answers as fast as in production.
    fn connect_loopback(&self, port: u16, timeout: Duration) -> std::io::Result<TcpStream> {
        crate::os::connect_loopback(port, timeout)
    }
}

#[cfg(feature = "desktop")]
impl crate::TrayTheme for Fake {
    fn is_light_taskbar(&self) -> bool {
        self.0.lock().light_taskbar
    }
}

pub(crate) fn platform(state: FakeState) -> Platform {
    let data_dir_override = state.lock().data_dir.clone();
    Platform {
        autostart: Box::new(Fake(state.clone())),
        paths: Box::new(Fake(state.clone())),
        processes: Box::new(Fake(state.clone())),
        signals: Box::new(Fake(state.clone())),
        path_env: Box::new(Fake(state.clone())),
        session: Box::new(Fake(state.clone())),
        linger: Box::new(Fake(state.clone())),
        net: Box::new(Fake(state.clone())),
        #[cfg(feature = "desktop")]
        tray_theme: Box::new(Fake(state.clone())),
        data_dir_override,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DEFAULT_PORT;
    use std::io::ErrorKind;
    use std::net::TcpListener;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn fake() -> (FakeState, Platform) {
        let state = FakeState::new(PathBuf::from("home"));
        let platform = Platform::fake(state.clone());
        (state, platform)
    }

    #[test]
    fn register_then_query_returns_argv_unchanged() {
        let (state, p) = fake();
        let argv = strings(&["/x/alweice-hub", "run", "--port", "7801"]);
        p.autostart.register(AutostartItem::Npm, &argv).unwrap();
        assert_eq!(
            p.autostart.query(AutostartItem::Npm).unwrap(),
            AutostartState::Registered {
                argv: argv.clone(),
                port: 7801
            }
        );
        assert_eq!(state.autostart_entry(AutostartItem::Npm), Some(argv));
        assert_eq!(
            p.autostart.query(AutostartItem::Desktop).unwrap(),
            AutostartState::NotRegistered
        );
    }

    #[test]
    fn port_defaults_without_flag() {
        let (_, p) = fake();
        p.autostart
            .register(AutostartItem::Npm, &strings(&["/x/alweice-hub", "run"]))
            .unwrap();
        match p.autostart.query(AutostartItem::Npm).unwrap() {
            AutostartState::Registered { port, .. } => assert_eq!(port, DEFAULT_PORT),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn unregister_removes_entry() {
        let (_, p) = fake();
        p.autostart
            .register(AutostartItem::Npm, &strings(&["x"]))
            .unwrap();
        p.autostart.unregister(AutostartItem::Npm).unwrap();
        assert_eq!(
            p.autostart.query(AutostartItem::Npm).unwrap(),
            AutostartState::NotRegistered
        );
        p.autostart.unregister(AutostartItem::Npm).unwrap();
    }

    #[test]
    fn unavailable_autostart() {
        let (state, p) = fake();
        state.set_autostart_available(false);
        assert_eq!(
            p.autostart.query(AutostartItem::Npm).unwrap(),
            AutostartState::Unavailable
        );
        assert!(matches!(
            p.autostart.register(AutostartItem::Npm, &strings(&["x"])),
            Err(PlatformError::Unsupported)
        ));
        assert_eq!(p.autostart.mechanism(), "fake");
    }

    #[test]
    fn spawn_then_kill() {
        let (state, p) = fake();
        let args = strings(&["run"]);
        let pid = p
            .processes
            .spawn_detached(Path::new("/x/alweice-hub"), &args)
            .unwrap();
        assert_eq!(
            state.spawned(),
            vec![(PathBuf::from("/x/alweice-hub"), args)]
        );
        assert!(p.processes.is_alive(pid));
        assert_eq!(
            p.processes.exe_path(pid),
            Some(PathBuf::from("/x/alweice-hub"))
        );
        p.processes.kill_force(pid).unwrap();
        assert_eq!(state.killed(), vec![pid]);
        assert!(!p.processes.is_alive(pid));
    }

    #[test]
    fn added_process_is_listed() {
        let (state, p) = fake();
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        state.add_process(42, PathBuf::from("/y/app"), t);
        assert!(p.processes.is_alive(42));
        assert_eq!(p.processes.start_time(42), Some(t));
        assert_eq!(p.processes.exe_paths(), vec![PathBuf::from("/y/app")]);
        assert!(!p.processes.is_alive(43));
    }

    #[test]
    fn find_other_cli_respects_existing_files_and_excludes() {
        let (state, p) = fake();
        let with_cli = tempfile::tempdir().unwrap();
        let empty = tempfile::tempdir().unwrap();
        std::fs::write(with_cli.path().join("alweice-hub"), b"").unwrap();
        state.set_path_dirs(vec![
            empty.path().to_path_buf(),
            with_cli.path().to_path_buf(),
        ]);
        assert_eq!(
            p.path_env.find_other_cli(&[]).unwrap(),
            Some(with_cli.path().join("alweice-hub"))
        );
        assert_eq!(
            p.path_env
                .find_other_cli(&[with_cli.path().to_path_buf()])
                .unwrap(),
            None
        );
    }

    #[test]
    fn spawn_hook_sees_each_spawn_and_may_change_the_state() {
        let (state, p) = fake();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (s, hook_state) = (seen.clone(), state.clone());
        state.on_spawn(move |pid, exe, args| {
            s.lock()
                .unwrap()
                .push((pid, exe.to_path_buf(), args.to_vec()));
            hook_state.remove_process(pid);
        });
        let pid = p
            .processes
            .spawn_detached(Path::new("/x/app"), &strings(&["--quit"]))
            .unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            vec![(pid, PathBuf::from("/x/app"), strings(&["--quit"]))]
        );
        assert!(!p.processes.is_alive(pid));
    }

    #[test]
    fn user_path_add_and_remove() {
        let (state, p) = fake();
        state.set_user_path(r"C:\x;;%USERPROFILE%\bin");
        p.path_env.add_user_path(Path::new(r"C:\a\bin")).unwrap();
        p.path_env.add_user_path(Path::new(r"c:\A\bin\")).unwrap();
        assert_eq!(state.user_path(), r"C:\x;;%USERPROFILE%\bin;C:\a\bin");
        p.path_env.remove_user_path(Path::new(r"C:\a\bin")).unwrap();
        p.path_env.remove_user_path(Path::new(r"C:\a\bin")).unwrap();
        assert_eq!(state.user_path(), r"C:\x;;%USERPROFILE%\bin");
    }

    #[test]
    fn exe_names_default_and_override() {
        let (state, p) = fake();
        assert_eq!(p.paths.cli_exe_name(), "alweice-hub");
        assert_eq!(p.paths.background_exe_name(), "alweice-hubw");
        state.set_exe_names("alweice-hub", "alweice-hub");
        assert_eq!(p.paths.background_exe_name(), "alweice-hub");
        assert_eq!(p.paths.home().unwrap(), PathBuf::from("home"));
    }

    #[test]
    #[should_panic(expected = "fake terminate_self")]
    fn terminate_self_panics() {
        let (_, p) = fake();
        p.processes.terminate_self();
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn tray_theme_follows_state() {
        let (state, p) = fake();
        assert!(!p.tray_theme.is_light_taskbar());
        state.set_light_taskbar(true);
        assert!(p.tray_theme.is_light_taskbar());
        state.set_light_taskbar(false);
        assert!(!p.tray_theme.is_light_taskbar());
    }

    #[test]
    fn session_and_linger_follow_state() {
        let (state, p) = fake();
        assert!(!p.session.has_interactive_desktop());
        state.set_interactive_desktop(true);
        assert!(p.session.has_interactive_desktop());
        assert_eq!(p.linger.lingering(), None);
        state.set_linger(Some(true));
        assert_eq!(p.linger.lingering(), Some(true));
    }

    #[tokio::test]
    async fn stop_signal_wakes_a_waiter() {
        let (state, p) = fake();
        let trigger = {
            let state = state.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                state.trigger_stop_signal();
            }
        };
        let both = async { tokio::join!(p.signals.wait_for_stop_signal(), trigger) };
        tokio::time::timeout(Duration::from_secs(5), both)
            .await
            .expect("wait_for_stop_signal did not complete");
    }

    #[tokio::test]
    async fn stop_signal_is_remembered() {
        let (state, p) = fake();
        state.trigger_stop_signal();
        tokio::time::timeout(Duration::from_secs(5), p.signals.wait_for_stop_signal())
            .await
            .expect("wait_for_stop_signal did not complete");
    }

    #[test]
    fn connect_loopback_reaches_a_listener() {
        let (_, p) = fake();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        p.net
            .connect_loopback(port, Duration::from_secs(5))
            .unwrap();
    }

    #[test]
    fn connect_loopback_refused_on_a_closed_port() {
        let (_, p) = fake();
        let port = {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let err = p
            .net
            .connect_loopback(port, Duration::from_secs(5))
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::ConnectionRefused);
    }

    #[test]
    fn connect_loopback_refused_within_200_ms() {
        let (_, p) = fake();
        let port = {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let started = std::time::Instant::now();
        let err = p
            .net
            .connect_loopback(port, Duration::from_secs(5))
            .unwrap_err();
        let elapsed = started.elapsed();
        assert_eq!(err.kind(), ErrorKind::ConnectionRefused);
        assert!(
            elapsed < Duration::from_millis(200),
            "refused after {elapsed:?}"
        );
    }
}
