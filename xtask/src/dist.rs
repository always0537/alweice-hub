//! `dist-win`: builds the Windows installer `alweice-hub-<version>-win-x64.exe` with Tauri's
//! NSIS bundler and the template in `desktop/src-tauri/windows/installer.nsi`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::ci::{cargo_program, npm_program};
use crate::{repo_root, versions};

pub const TEST_FAIL_AFTER_STOP: &str = "--test-fail-after-stop";
const TEST_DIR: &str = "test-fail-after-stop";

/// The name the Release carries.
pub fn setup_name(version: &str) -> String {
    format!("alweice-hub-{version}-win-x64.exe")
}

/// The one file Tauri's bundler made for `version` (`<product>_<version>_x64-setup.exe`).
pub fn pick_setup(names: &[String], version: &str) -> Result<String, String> {
    let suffix = format!("_{version}_x64-setup.exe");
    let found: Vec<&String> = names.iter().filter(|n| n.ends_with(&suffix)).collect();
    match found.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(format!("No *{suffix} was built")),
        _ => Err(format!("More than one *{suffix}: {found:?}")),
    }
}

/// Where the installer is copied to: `<target>/dist`, or its test subfolder.
pub fn dist_dir(target: &Path, test_build: bool) -> PathBuf {
    let dist = target.join("dist");
    if test_build {
        dist.join(TEST_DIR)
    } else {
        dist
    }
}

/// `build --config <installer config> [--config <test config>]`, every path absolute so the
/// working directory does not matter.
pub fn tauri_args(
    installer_config: &Path,
    test_config: Option<&Path>,
) -> Result<Vec<OsString>, String> {
    let mut args: Vec<OsString> = vec!["build".into()];
    for config in std::iter::once(installer_config).chain(test_config) {
        if !config.is_absolute() {
            return Err(format!("{} is not an absolute path", config.display()));
        }
        args.push("--config".into());
        args.push(config.as_os_str().to_owned());
    }
    Ok(args)
}

/// The `--config` that points `installerHooks` at `hooks` (merged after the installer config).
pub fn test_config_json(hooks: &Path) -> String {
    serde_json::json!({
        "bundle": { "windows": { "nsis": { "installerHooks": hooks.to_string_lossy() } } }
    })
    .to_string()
}

/// `target_directory` from `cargo metadata` (CARGO_TARGET_DIR when set).
pub fn target_dir(root: &Path) -> Result<PathBuf, String> {
    let out = Command::new(cargo_program())
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("Cannot run cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let value: serde_json::Value = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("Cannot parse cargo metadata: {e}"))?;
    value["target_directory"]
        .as_str()
        .map(PathBuf::from)
        .ok_or_else(|| "cargo metadata has no target_directory".to_string())
}

fn ok(cmd: &mut Command) -> Result<(), String> {
    match cmd.status() {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("{:?} failed: {s}", cmd.get_program())),
        Err(e) => Err(format!("Cannot run {:?}: {e}", cmd.get_program())),
    }
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    }
    std::fs::copy(from, to)
        .map(|_| ())
        .map_err(|e| format!("Cannot copy {} to {}: {e}", from.display(), to.display()))
}

fn build(test_build: bool) -> Result<PathBuf, String> {
    let root = repo_root();
    let ui = root.join("desktop").join("ui");
    let tauri_dir = root.join("desktop").join("src-tauri");
    let tauri = ui.join("node_modules").join(".bin").join("tauri.cmd");
    if !tauri.is_file() {
        return Err("run npm ci in desktop/ui first".to_string());
    }
    let target = target_dir(&root)?;
    let version = versions::workspace_version(&root)?;

    // tauri.conf.json has no beforeBuildCommand; the window UI is built here, as `xtask ci` does.
    ok(Command::new(npm_program("npm"))
        .args(["run", "build"])
        .current_dir(&ui))?;

    ok(Command::new(cargo_program())
        .args(["build", "--release", "-p", "hub-cli"])
        .current_dir(&root))?;
    copy(
        &target.join("release").join("alweice-hub.exe"),
        &tauri_dir.join("bin").join("alweice-hub.exe"),
    )?;

    let nsis = target.join("release").join("bundle").join("nsis");
    if let Ok(entries) = std::fs::read_dir(&nsis) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().ends_with("-setup.exe") {
                std::fs::remove_file(entry.path())
                    .map_err(|e| format!("Cannot delete {}: {e}", entry.path().display()))?;
            }
        }
    }

    let test_config = if test_build {
        let tmp = target.join("dist-win-tmp");
        std::fs::create_dir_all(&tmp)
            .map_err(|e| format!("Cannot create {}: {e}", tmp.display()))?;
        let hooks = tmp.join("test-fail-after-stop.nsh");
        std::fs::write(&hooks, "!define ALWEICE_TEST_FAIL_AFTER_STOP\n")
            .map_err(|e| format!("Cannot write {}: {e}", hooks.display()))?;
        let config = tmp.join("test-fail-after-stop.json");
        std::fs::write(&config, test_config_json(&hooks))
            .map_err(|e| format!("Cannot write {}: {e}", config.display()))?;
        Some(config)
    } else {
        None
    };
    let args = tauri_args(
        &tauri_dir.join("tauri.installer.conf.json"),
        test_config.as_deref(),
    )?;
    ok(Command::new(&tauri).args(&args).current_dir(&tauri_dir))?;

    let names: Vec<String> = std::fs::read_dir(&nsis)
        .map_err(|e| format!("Cannot read {}: {e}", nsis.display()))?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    let built = nsis.join(pick_setup(&names, &version)?);
    let dest = dist_dir(&target, test_build).join(setup_name(&version));
    copy(&built, &dest)?;
    Ok(dest)
}

pub fn run(args: &[String]) -> bool {
    let test_build = match args {
        [] => false,
        [flag] if flag == TEST_FAIL_AFTER_STOP => true,
        _ => {
            eprint!("{}", crate::USAGE);
            return false;
        }
    };
    if !cfg!(windows) {
        eprintln!("dist-win builds the Windows installer and runs on Windows only");
        return false;
    }
    match build(test_build) {
        Ok(path) => {
            println!("{}", path.display());
            true
        }
        Err(e) => {
            eprintln!("dist-win: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn picks_the_one_setup_of_the_version() {
        let list = names(&[
            "Alweice Hub_0.1.9_x64-setup.exe",
            "Alweice Hub_0.2.0_x64-setup.exe",
            "Alweice Hub_0.2.0_x64-setup.nsi",
            "other.txt",
        ]);
        assert_eq!(
            pick_setup(&list, "0.2.0").unwrap(),
            "Alweice Hub_0.2.0_x64-setup.exe"
        );
    }

    #[test]
    fn none_or_two_is_an_error() {
        assert!(pick_setup(&names(&["Alweice Hub_0.1.9_x64-setup.exe"]), "0.2.0").is_err());
        assert!(pick_setup(&[], "0.2.0").is_err());
        let two = names(&["A_0.2.0_x64-setup.exe", "B_0.2.0_x64-setup.exe"]);
        assert!(pick_setup(&two, "0.2.0").is_err());
    }

    #[test]
    fn release_name_and_folders() {
        assert_eq!(setup_name("0.2.0"), "alweice-hub-0.2.0-win-x64.exe");
        let target = Path::new("t");
        assert_eq!(dist_dir(target, false), Path::new("t").join("dist"));
        assert_eq!(
            dist_dir(target, true),
            Path::new("t").join("dist").join("test-fail-after-stop")
        );
    }

    #[test]
    fn config_arguments_are_absolute() {
        let root = repo_root();
        let installer = root.join("desktop/src-tauri/tauri.installer.conf.json");
        let test = root.join("target/dist-win-tmp/test.json");
        let args = tauri_args(&installer, Some(&test)).unwrap();
        assert_eq!(args[0], "build");
        let configs: Vec<&OsString> = args
            .iter()
            .skip(1)
            .collect::<Vec<_>>()
            .chunks(2)
            .map(|pair| {
                assert_eq!(pair[0], "--config");
                pair[1]
            })
            .collect();
        assert_eq!(configs.len(), 2);
        assert!(configs.iter().all(|c| Path::new(c).is_absolute()));
        assert!(tauri_args(Path::new("relative.json"), None).is_err());
    }

    #[test]
    fn test_config_points_at_the_hooks() {
        let hooks = repo_root().join("target").join("hooks dir").join("x.nsh");
        let value: serde_json::Value = serde_json::from_str(&test_config_json(&hooks)).unwrap();
        assert_eq!(
            value["bundle"]["windows"]["nsis"]["installerHooks"],
            hooks.to_string_lossy().as_ref()
        );
    }

    #[test]
    fn workspace_version_names_the_setup() {
        let v = versions::workspace_version(&repo_root()).unwrap();
        assert_eq!(setup_name(&v), format!("alweice-hub-{v}-win-x64.exe"));
    }
}
