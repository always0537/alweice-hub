//! A platform for tests: a home folder of the test's choosing, plain files, a shutdown signal
//! the test triggers, and processes, login start, user services and linger kept in memory.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::Notify;

use crate::common::{home_from, replace_file};
use crate::{OsNames, Platform, ShutdownFuture};

#[derive(Default)]
struct Shutdown {
    triggered: AtomicBool,
    notify: Notify,
}

/// What `FakePlatform::process_started_at` reports for every pid unless a test sets another.
pub const FAKE_STARTED_AT: u64 = 1_700_000_000_000;

/// One `spawn_detached`, `spawn_outside_service` or `spawn_beside` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spawned {
    pub exe: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    pub env_remove: Vec<String>,
    pub pid: u32,
    /// `spawn_outside_service`'s `under_service`; `None` for the others.
    pub under_service: Option<bool>,
    /// `spawn_beside`'s `beside`; `None` for the others.
    pub beside: Option<u32>,
}

/// The fake's processes and OS settings; tests read and change it through
/// [`FakePlatform::state`].
#[derive(Debug)]
pub struct FakeState {
    /// What `process_started_at` returns for a pid that is alive.
    pub started_at: u64,
    /// The pids `is_alive` says yes to; `None` means every pid (the default).
    pub alive: Option<BTreeSet<u32>>,
    pub terminated: Vec<u32>,
    pub spawned: Vec<Spawned>,
    /// Whether `spawn_outside_service` fails (records nothing) instead.
    pub spawn_outside_service_fails: bool,
    pub next_pid: u32,
    /// What `bound_to_session` says (false unless a test sets it).
    pub bound_to_session: bool,
    /// What `has_run_values` says (false, like Linux, unless a test sets it).
    pub has_run_values: bool,
    pub run_values: BTreeMap<String, String>,
    pub disabled_in_task_manager: BTreeSet<String>,
    pub user_services: bool,
    pub units: BTreeMap<String, String>,
    pub enabled_units: BTreeSet<String>,
    pub started_units: Vec<String>,
    pub stopped_units: Vec<String>,
    /// Whether `enable_linger_no_ask` succeeds.
    pub linger_allowed: bool,
    pub linger: BTreeSet<String>,
    /// What `linger_without_user_bus` answers for every user (`None`, no `loginctl`, unless a test
    /// sets it).
    pub linger_without_bus: Option<bool>,
    pub user: String,
    pub computer: String,
    /// The folders `user_path_add` put on PATH.
    pub user_path: Vec<PathBuf>,
    /// What `can_delete_running_exe` says (true, like Linux, unless a test sets it).
    pub can_delete_running_exe: bool,
    /// How many times `remove_old_cleanup_copies` was called.
    pub cleanup_copies_removed: u32,
}

impl Default for FakeState {
    fn default() -> FakeState {
        FakeState {
            started_at: FAKE_STARTED_AT,
            alive: None,
            terminated: Vec::new(),
            spawned: Vec::new(),
            spawn_outside_service_fails: false,
            next_pid: 40_000,
            bound_to_session: false,
            has_run_values: false,
            run_values: BTreeMap::new(),
            disabled_in_task_manager: BTreeSet::new(),
            user_services: true,
            units: BTreeMap::new(),
            enabled_units: BTreeSet::new(),
            started_units: Vec::new(),
            stopped_units: Vec::new(),
            linger_allowed: true,
            linger: BTreeSet::new(),
            linger_without_bus: None,
            user: "tester".to_string(),
            computer: "TEST-PC".to_string(),
            user_path: Vec::new(),
            can_delete_running_exe: true,
            cleanup_copies_removed: 0,
        }
    }
}

#[derive(Clone)]
pub struct FakePlatform {
    home: Option<PathBuf>,
    shutdown: Arc<Shutdown>,
    state: Arc<Mutex<FakeState>>,
}

impl FakePlatform {
    fn record_spawn(
        &self,
        exe: &Path,
        args: &[OsString],
        cwd: &Path,
        env_remove: &[&str],
        under_service: Option<bool>,
        beside: Option<u32>,
    ) -> u32 {
        let mut state = self.state();
        let pid = state.next_pid;
        state.next_pid += 1;
        if let Some(alive) = state.alive.as_mut() {
            alive.insert(pid);
        }
        state.spawned.push(Spawned {
            exe: exe.to_path_buf(),
            args: args.to_vec(),
            cwd: cwd.to_path_buf(),
            env_remove: env_remove.iter().map(|s| s.to_string()).collect(),
            pid,
            under_service,
            beside,
        });
        pid
    }

    pub fn new(home: impl Into<PathBuf>) -> FakePlatform {
        FakePlatform {
            home: Some(home.into()),
            shutdown: Arc::default(),
            state: Arc::default(),
        }
    }

    /// `home_dir` fails as when the home folder variable is missing.
    pub fn without_home() -> FakePlatform {
        FakePlatform {
            home: None,
            shutdown: Arc::default(),
            state: Arc::default(),
        }
    }

    /// Completes every `wait_for_shutdown`, including later ones.
    pub fn trigger_shutdown(&self) {
        self.shutdown.triggered.store(true, Ordering::SeqCst);
        self.shutdown.notify.notify_waiters();
    }

    /// The fake's processes and settings, to set up or check.
    pub fn state(&self) -> MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn unsupported(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("{what} is off in this fake"),
    )
}

impl Platform for FakePlatform {
    fn home_dir(&self) -> io::Result<PathBuf> {
        home_from(self.home.clone().map(PathBuf::into_os_string))
    }

    fn create_private_dir(&self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(path)
    }

    fn write_private_file(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        replace_file(path, bytes, |tmp| File::create_new(tmp))
    }

    fn wait_for_shutdown(&self) -> ShutdownFuture {
        let shutdown = self.shutdown.clone();
        Box::pin(async move {
            loop {
                let notified = shutdown.notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if shutdown.triggered.load(Ordering::SeqCst) {
                    return Ok(());
                }
                notified.await;
            }
        })
    }

    fn process_started_at(&self, pid: u32) -> Option<u64> {
        let state = self.state();
        let alive = state.alive.as_ref().is_none_or(|a| a.contains(&pid));
        alive.then_some(state.started_at)
    }

    fn is_alive(&self, pid: u32) -> bool {
        self.state().alive.as_ref().is_none_or(|a| a.contains(&pid))
    }

    fn terminate(&self, pid: u32) -> io::Result<()> {
        let mut state = self.state();
        state.terminated.push(pid);
        if let Some(alive) = state.alive.as_mut() {
            alive.remove(&pid);
        }
        Ok(())
    }

    fn spawn_detached(
        &self,
        exe: &Path,
        args: &[OsString],
        cwd: &Path,
        env_remove: &[&str],
    ) -> io::Result<u32> {
        Ok(self.record_spawn(exe, args, cwd, env_remove, None, None))
    }

    fn spawn_outside_service(
        &self,
        exe: &Path,
        args: &[OsString],
        cwd: &Path,
        env_remove: &[&str],
        under_service: bool,
    ) -> io::Result<u32> {
        if self.state().spawn_outside_service_fails {
            return Err(io::Error::other(
                "cannot start systemd-run: off in this fake",
            ));
        }
        Ok(self.record_spawn(exe, args, cwd, env_remove, Some(under_service), None))
    }

    fn spawn_beside(
        &self,
        beside: u32,
        exe: &Path,
        args: &[OsString],
        cwd: &Path,
        env_remove: &[&str],
    ) -> io::Result<u32> {
        Ok(self.record_spawn(exe, args, cwd, env_remove, None, Some(beside)))
    }

    fn bound_to_session(&self) -> bool {
        self.state().bound_to_session
    }

    fn has_run_values(&self) -> bool {
        self.state().has_run_values
    }

    fn run_value_get(&self, name: &str) -> io::Result<Option<String>> {
        Ok(self.state().run_values.get(name).cloned())
    }

    fn run_value_set(&self, name: &str, command: &str) -> io::Result<()> {
        self.state()
            .run_values
            .insert(name.to_string(), command.to_string());
        Ok(())
    }

    fn run_value_remove(&self, name: &str) -> io::Result<()> {
        self.state().run_values.remove(name);
        Ok(())
    }

    fn run_value_disabled_in_task_manager(&self, name: &str) -> bool {
        self.state().disabled_in_task_manager.contains(name)
    }

    fn run_value_enable_in_task_manager(&self, name: &str) -> io::Result<()> {
        self.state().disabled_in_task_manager.remove(name);
        Ok(())
    }

    fn user_services_available(&self) -> bool {
        self.state().user_services
    }

    fn write_user_unit(&self, name: &str, contents: &str) -> io::Result<()> {
        let mut state = self.state();
        if !state.user_services {
            return Err(unsupported("systemd"));
        }
        state.units.insert(name.to_string(), contents.to_string());
        Ok(())
    }

    fn user_unit_exists(&self, name: &str) -> bool {
        self.state().units.contains_key(name)
    }

    fn enable_user_unit(&self, name: &str) -> io::Result<()> {
        let mut state = self.state();
        if !state.user_services || !state.units.contains_key(name) {
            return Err(unsupported("the unit"));
        }
        state.enabled_units.insert(name.to_string());
        Ok(())
    }

    fn disable_user_unit(&self, name: &str) -> io::Result<()> {
        let mut state = self.state();
        if !state.user_services {
            return Err(unsupported("systemd"));
        }
        state.enabled_units.remove(name);
        Ok(())
    }

    fn user_unit_enabled(&self, name: &str) -> bool {
        let state = self.state();
        state.user_services && state.enabled_units.contains(name)
    }

    fn start_user_unit(&self, name: &str) -> io::Result<()> {
        let mut state = self.state();
        if !state.user_services {
            return Err(unsupported("systemd"));
        }
        state.started_units.push(name.to_string());
        Ok(())
    }

    fn stop_user_unit_no_block(&self, name: &str) -> io::Result<()> {
        let mut state = self.state();
        if !state.user_services {
            return Err(unsupported("systemd"));
        }
        state.stopped_units.push(name.to_string());
        Ok(())
    }

    fn remove_user_unit(&self, name: &str) -> io::Result<()> {
        let mut state = self.state();
        state.enabled_units.remove(name);
        state.units.remove(name);
        Ok(())
    }

    fn enable_linger_no_ask(&self, user: &str) -> io::Result<()> {
        let mut state = self.state();
        if !state.linger_allowed {
            return Err(unsupported("linger"));
        }
        state.linger.insert(user.to_string());
        Ok(())
    }

    fn linger_enabled(&self, user: &str) -> bool {
        self.state().linger.contains(user)
    }

    fn linger_without_user_bus(&self, _user: &str) -> Option<bool> {
        self.state().linger_without_bus
    }

    fn current_user_name(&self) -> io::Result<String> {
        Ok(self.state().user.clone())
    }

    fn computer_name(&self) -> io::Result<String> {
        Ok(self.state().computer.clone())
    }

    fn user_path_add(&self, bin: &Path, _data_dir: &Path, _names: &OsNames) -> io::Result<bool> {
        let mut state = self.state();
        if state.user_path.iter().any(|p| p == bin) {
            return Ok(false);
        }
        state.user_path.push(bin.to_path_buf());
        Ok(true)
    }

    fn user_path_remove(&self, bin: &Path, _data_dir: &Path, _names: &OsNames) -> io::Result<()> {
        self.state().user_path.retain(|p| p != bin);
        Ok(())
    }

    fn user_path_contains(&self, bin: &Path, _data_dir: &Path, _names: &OsNames) -> bool {
        self.state().user_path.iter().any(|p| p == bin)
    }

    fn can_delete_running_exe(&self) -> bool {
        self.state().can_delete_running_exe
    }

    fn copy_self_to_temp(&self) -> io::Result<PathBuf> {
        if self.state().can_delete_running_exe {
            return Err(unsupported("copy_self_to_temp"));
        }
        let home = self.home_dir()?;
        Ok(home.join(format!("alweice-hub-cleanup-{}.exe", std::process::id())))
    }

    fn remove_old_cleanup_copies(&self) {
        self.state().cleanup_copies_removed += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::tmp_leftovers;
    use std::time::Duration;

    #[test]
    fn home_is_what_the_test_gave() {
        assert_eq!(
            FakePlatform::new("/h").home_dir().unwrap(),
            PathBuf::from("/h")
        );
        assert_eq!(
            FakePlatform::without_home()
                .home_dir()
                .unwrap_err()
                .to_string(),
            "Cannot find the home folder."
        );
    }

    #[test]
    fn writes_and_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let p = FakePlatform::new(dir.path());
        let sub = dir.path().join("a").join("b");
        p.create_private_dir(&sub).unwrap();
        let f = sub.join("token");
        p.write_private_file(&f, b"one").unwrap();
        p.write_private_file(&f, b"two").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"two");
        assert!(tmp_leftovers(&sub).is_empty());
    }

    #[test]
    fn processes_are_all_alive_with_a_fixed_start_time_until_a_test_says_otherwise() {
        let p = FakePlatform::new("/h");
        assert!(p.is_alive(123));
        assert_eq!(p.process_started_at(123), Some(1_700_000_000_000));
        p.state().alive = Some([7].into());
        p.state().started_at = 5;
        assert!(!p.is_alive(123));
        assert_eq!(p.process_started_at(123), None);
        assert_eq!(p.process_started_at(7), Some(5));
        p.terminate(7).unwrap();
        assert!(!p.is_alive(7));
        assert_eq!(p.state().terminated, vec![7]);
    }

    #[test]
    fn spawn_records_and_makes_a_live_pid() {
        let p = FakePlatform::new("/h");
        p.state().alive = Some(BTreeSet::new());
        let pid = p
            .spawn_detached(
                Path::new("/bin/x"),
                &[OsString::from("serve")],
                Path::new("/d"),
                &["HUB_PORT"],
            )
            .unwrap();
        assert!(p.is_alive(pid));
        let spawned = p.state().spawned.clone();
        assert_eq!(spawned.len(), 1);
        assert_eq!(spawned[0].env_remove, vec!["HUB_PORT".to_string()]);
        assert_eq!(spawned[0].pid, pid);
        assert_eq!(spawned[0].under_service, None);
    }

    #[test]
    fn spawn_beside_records_beside_what() {
        let p = FakePlatform::new("/h");
        let pid = p
            .spawn_beside(7, Path::new("/d/bin/x"), &[], Path::new("/d"), &["GONE"])
            .unwrap();
        assert_eq!(
            p.state().spawned,
            [Spawned {
                exe: PathBuf::from("/d/bin/x"),
                args: Vec::new(),
                cwd: PathBuf::from("/d"),
                env_remove: vec!["GONE".to_string()],
                pid,
                under_service: None,
                beside: Some(7),
            }]
        );
    }

    #[test]
    fn spawn_outside_service_records_where_it_runs_or_fails() {
        let p = FakePlatform::new("/h");
        p.state().alive = Some(BTreeSet::new());
        let args = [OsString::from("update")];
        for under_service in [true, false] {
            let pid = p
                .spawn_outside_service(
                    Path::new("/d/bin/x"),
                    &args,
                    Path::new("/d"),
                    &[],
                    under_service,
                )
                .unwrap();
            assert!(p.is_alive(pid));
            let last = p.state().spawned.last().cloned().unwrap();
            assert_eq!(
                last,
                Spawned {
                    exe: PathBuf::from("/d/bin/x"),
                    args: args.to_vec(),
                    cwd: PathBuf::from("/d"),
                    env_remove: Vec::new(),
                    pid,
                    under_service: Some(under_service),
                    beside: None,
                }
            );
        }
        p.state().spawn_outside_service_fails = true;
        assert!(
            p.spawn_outside_service(Path::new("/d/bin/x"), &args, Path::new("/d"), &[], true)
                .is_err()
        );
        assert_eq!(p.state().spawned.len(), 2);
    }

    #[test]
    fn run_values_units_and_linger() {
        let p = FakePlatform::new("/h");
        p.run_value_set("T", "cmd").unwrap();
        assert_eq!(p.run_value_get("T").unwrap().as_deref(), Some("cmd"));
        assert!(!p.run_value_disabled_in_task_manager("T"));
        p.state().disabled_in_task_manager.insert("T".to_string());
        assert!(p.run_value_disabled_in_task_manager("T"));
        p.run_value_remove("T").unwrap();
        p.run_value_remove("T").unwrap();
        assert_eq!(p.run_value_get("T").unwrap(), None);

        assert!(p.enable_user_unit("u").is_err(), "no unit file yet");
        p.write_user_unit("u", "[Unit]").unwrap();
        assert!(p.user_unit_exists("u"));
        p.enable_user_unit("u").unwrap();
        assert!(p.user_unit_enabled("u"));
        p.disable_user_unit("u").unwrap();
        assert!(!p.user_unit_enabled("u"));

        let user = p.current_user_name().unwrap();
        assert!(!p.linger_enabled(&user));
        p.enable_linger_no_ask(&user).unwrap();
        assert!(p.linger_enabled(&user));
        p.state().linger_allowed = false;
        assert!(p.enable_linger_no_ask("other").is_err());

        p.state().user_services = false;
        assert!(!p.user_services_available());
        assert!(p.write_user_unit("v", "x").is_err());
    }

    #[test]
    fn user_path_and_deleting_the_running_exe() {
        let p = FakePlatform::new("/h");
        let names = OsNames {
            path_value: "P".to_string(),
            home: PathBuf::from("/h"),
        };
        let (bin, data) = (Path::new("/d/bin"), Path::new("/d"));
        assert!(!p.user_path_contains(bin, data, &names));
        assert!(p.user_path_add(bin, data, &names).unwrap());
        assert!(!p.user_path_add(bin, data, &names).unwrap());
        assert!(p.user_path_contains(bin, data, &names));
        p.user_path_remove(bin, data, &names).unwrap();
        assert!(!p.user_path_contains(bin, data, &names));

        assert!(p.can_delete_running_exe());
        assert!(p.copy_self_to_temp().is_err());
        p.state().can_delete_running_exe = false;
        assert!(p.copy_self_to_temp().unwrap().starts_with("/h"));
    }

    #[tokio::test]
    async fn shutdown_wakes_a_waiter_and_is_remembered() {
        let p = FakePlatform::new("/h");
        let waiting = p.wait_for_shutdown();
        let trigger = {
            let p = p.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                p.trigger_shutdown();
            }
        };
        let both = async { tokio::join!(waiting, trigger).0 };
        tokio::time::timeout(Duration::from_secs(5), both)
            .await
            .unwrap()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), p.wait_for_shutdown())
            .await
            .unwrap()
            .unwrap();
    }
}
