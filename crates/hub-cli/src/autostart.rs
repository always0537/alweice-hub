//! `autostart on|off` and keeping the login item on the current version's copy. Neither starts
//! nor stops the core.

use std::path::{Path, PathBuf};

use hub_core::log;
use hub_core::runtime::{self, ensure_runtime_copy};
use hub_platform::{AutostartItem, AutostartState, Platform};

use crate::common::{log_path, query_npm, run_args};

/// What the login item runs: the background executable of this version's copy, `run`, and the
/// port unless it is the default.
fn login_argv(exe: &Path, port: u16) -> Vec<String> {
    let mut argv = vec![exe.to_string_lossy().into_owned()];
    argv.extend(run_args(port));
    argv
}

fn copy_exe(platform: &Platform, dir: &Path) -> PathBuf {
    dir.join(platform.paths.background_exe_name())
}

/// `Ok` is the line for stdout, `Err` the line for stderr (exit code 1).
pub fn autostart_on(platform: &Platform, data_dir: &Path, port: u16) -> Result<String, String> {
    let mechanism = platform.autostart.mechanism();
    if query_npm(platform) == Some(AutostartState::Unavailable) {
        return Err(format!(
            "This machine can't start the core at login (no {mechanism})."
        ));
    }
    let see_log = || log_path(platform, data_dir).display().to_string();
    let dir = ensure_runtime_copy(platform, data_dir).map_err(|e| {
        let target = runtime::version_dir(data_dir);
        log::append(
            platform,
            "cli",
            &format!("could not prepare {}: {e}", target.display()),
        );
        format!(
            "Could not prepare {}: {e}. See {}",
            target.display(),
            see_log()
        )
    })?;
    let argv = login_argv(&copy_exe(platform, &dir), port);
    platform
        .autostart
        .register(AutostartItem::Npm, &argv)
        .map_err(|e| {
            log::append(
                platform,
                "cli",
                &format!("could not register the login item: {e}"),
            );
            format!("Could not register the login item: {e}. See {}", see_log())
        })?;
    Ok(format!("Starts at login ({mechanism})."))
}

pub fn autostart_off(platform: &Platform, data_dir: &Path) -> Result<String, String> {
    // An item that cannot be read may still exist, so it is removed all the same.
    if let Some(AutostartState::NotRegistered | AutostartState::Unavailable) = query_npm(platform) {
        return Ok("Not registered.".to_string());
    }
    platform
        .autostart
        .unregister(AutostartItem::Npm)
        .map_err(|e| {
            log::append(
                platform,
                "cli",
                &format!("could not remove the login item: {e}"),
            );
            format!(
                "Could not remove the login item: {e}. See {}",
                log_path(platform, data_dir).display()
            )
        })?;
    Ok("No longer starts at login.".to_string())
}

/// After a successful `start`: a registered login item that runs anything but this version's
/// copy is pointed at it, keeping the item's own port. Failures are only logged.
pub fn repoint_autostart(platform: &Platform, data_dir: &Path) {
    let Some(AutostartState::Registered { argv, port }) = query_npm(platform) else {
        return;
    };
    let exe = copy_exe(platform, &runtime::version_dir(data_dir));
    if argv.first().is_some_and(|first| Path::new(first) == exe) {
        return;
    }
    if let Err(e) = platform
        .autostart
        .register(AutostartItem::Npm, &login_argv(&exe, port))
    {
        log::append(
            platform,
            "cli",
            &format!("could not point the login item at {}: {e}", exe.display()),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_platform::FakeState;

    struct Setup {
        _dir: tempfile::TempDir,
        data: PathBuf,
        state: FakeState,
        platform: Platform,
    }

    fn setup() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        // An existing copy is reused, so the test binary's own folder is never copied.
        std::fs::create_dir_all(data.join("runtime").join("0.2.0")).unwrap();
        let state = FakeState::new(dir.path().join("home")).with_data_dir(data.clone());
        let platform = Platform::fake(state.clone());
        Setup {
            _dir: dir,
            data,
            state,
            platform,
        }
    }

    fn exe(data: &Path, version: &str) -> String {
        data.join("runtime")
            .join(version)
            .join("alweice-hubw")
            .to_string_lossy()
            .into_owned()
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn unavailable_mechanism() {
        let s = setup();
        s.state.set_autostart_available(false);
        assert_eq!(
            autostart_on(&s.platform, &s.data, 7801),
            Err("This machine can't start the core at login (no fake).".to_string())
        );
    }

    #[test]
    fn on_registers_the_copy_without_starting_it() {
        let s = setup();
        assert_eq!(
            autostart_on(&s.platform, &s.data, 7801),
            Ok("Starts at login (fake).".to_string())
        );
        assert_eq!(
            s.state.autostart_entry(AutostartItem::Npm),
            Some(vec![
                exe(&s.data, "0.2.0"),
                "run".into(),
                "--port".into(),
                "7801".into()
            ])
        );
        assert!(s.state.spawned().is_empty());
    }

    #[test]
    fn default_port_is_left_out() {
        let s = setup();
        autostart_on(&s.platform, &s.data, 7800).unwrap();
        assert_eq!(
            s.state.autostart_entry(AutostartItem::Npm),
            Some(vec![exe(&s.data, "0.2.0"), "run".into()])
        );
    }

    #[test]
    fn off_removes_and_repeats_quietly() {
        let s = setup();
        autostart_on(&s.platform, &s.data, 7801).unwrap();
        assert_eq!(
            autostart_off(&s.platform, &s.data),
            Ok("No longer starts at login.".to_string())
        );
        assert_eq!(s.state.autostart_entry(AutostartItem::Npm), None);
        assert_eq!(
            autostart_off(&s.platform, &s.data),
            Ok("Not registered.".to_string())
        );
    }

    #[test]
    fn failed_copy_leaves_the_entry_alone() {
        let s = setup();
        let old = strings(&["/old/alweice-hubw", "run"]);
        s.platform
            .autostart
            .register(AutostartItem::Npm, &old)
            .unwrap();
        std::fs::remove_dir_all(s.data.join("runtime")).unwrap();
        std::fs::write(s.data.join("runtime"), b"").unwrap();
        let err = autostart_on(&s.platform, &s.data, 7801).unwrap_err();
        assert!(err.starts_with("Could not prepare"), "{err}");
        assert_eq!(s.state.autostart_entry(AutostartItem::Npm), Some(old));
    }

    #[test]
    fn repoint_keeps_the_items_port() {
        let s = setup();
        let old = vec![
            exe(&s.data, "0.1.9"),
            "run".into(),
            "--port".into(),
            "7805".into(),
        ];
        s.platform
            .autostart
            .register(AutostartItem::Npm, &old)
            .unwrap();
        repoint_autostart(&s.platform, &s.data);
        assert_eq!(
            s.state.autostart_entry(AutostartItem::Npm),
            Some(vec![
                exe(&s.data, "0.2.0"),
                "run".into(),
                "--port".into(),
                "7805".into()
            ])
        );
    }

    #[test]
    fn repoint_without_port_stays_without() {
        let s = setup();
        let old = vec![exe(&s.data, "0.1.9"), "run".into()];
        s.platform
            .autostart
            .register(AutostartItem::Npm, &old)
            .unwrap();
        repoint_autostart(&s.platform, &s.data);
        assert_eq!(
            s.state.autostart_entry(AutostartItem::Npm),
            Some(vec![exe(&s.data, "0.2.0"), "run".into()])
        );
    }

    #[test]
    fn repoint_leaves_a_current_entry() {
        let s = setup();
        // A trailing extra argument shows whether the entry was rewritten.
        let current = vec![exe(&s.data, "0.2.0"), "run".into(), "extra".into()];
        s.platform
            .autostart
            .register(AutostartItem::Npm, &current)
            .unwrap();
        repoint_autostart(&s.platform, &s.data);
        assert_eq!(s.state.autostart_entry(AutostartItem::Npm), Some(current));
    }

    #[test]
    fn repoint_does_nothing_without_an_entry() {
        let s = setup();
        repoint_autostart(&s.platform, &s.data);
        assert_eq!(s.state.autostart_entry(AutostartItem::Npm), None);
        s.state.set_autostart_available(false);
        repoint_autostart(&s.platform, &s.data);
        assert_eq!(s.state.autostart_entry(AutostartItem::Npm), None);
    }
}
