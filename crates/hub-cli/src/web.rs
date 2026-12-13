//! `alweice-hub web install` and `web uninstall`: the web app in `<data folder>/bin/alweice-web/`,
//! next to the installed executable, where the core looks for it on every request. Neither
//! restarts the core.
//!
//! The archive and `SHA256SUMS` come from this executable's own version's Release
//! (`hub_client::release`), so the web app is always the CLI's version; the CLI refuses when the
//! running core is another version. The new files are unpacked into `alweice-web.new/` and only
//! then swapped in by renaming, so the core never serves half a web app.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::Subcommand;
use hub_client::install_lock::{self, LockError};
use hub_client::release;

use crate::autostart::Ctx;
use crate::{config, manage, paths, version};

/// The web app archive on every Release.
pub const ARCHIVE: &str = "alweice-web.tar.gz";

pub const PASSWORD_HINT: &str = "Set a web sign-in password with: alweice-hub password set";

#[derive(Subcommand)]
pub enum WebCommand {
    /// Download and install the web app of this version
    Install,
    /// Remove the web app; the core keeps running
    Uninstall,
}

pub fn run(ctx: &Ctx, command: WebCommand) -> ExitCode {
    match command {
        WebCommand::Install => install(ctx),
        WebCommand::Uninstall => uninstall(ctx),
    }
}

/// The lock, or the message to print.
pub fn lock(ctx: &Ctx) -> Result<install_lock::Guard, String> {
    install_lock::acquire(&ctx.data_dir).map_err(|e| match e {
        LockError::Busy => install_lock::BUSY.to_string(),
        other => other.to_string(),
    })
}

fn sibling(dir: &Path, ending: &str) -> PathBuf {
    let mut name = dir.file_name().unwrap_or_default().to_os_string();
    name.push(ending);
    dir.with_file_name(name)
}

/// Removes a file or a folder; one that is not there is fine.
pub fn remove_any(path: &Path) -> io::Result<()> {
    let result = match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) => Err(e),
    };
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// `fs::rename`, tried again for up to 5 s while it is refused: on Windows a folder cannot be
/// renamed while the core has one of its files open, which lasts as long as one request
/// (`PermissionDenied`), and a file cannot be renamed while another process holds it open
/// without sharing it (a sharing violation, `hub_platform::is_file_in_use`), which an update
/// that renames the installed executable must outwait.
pub fn rename_retry(from: &Path, to: &Path) -> io::Result<()> {
    let mut tries = 0;
    loop {
        match fs::rename(from, to) {
            Err(e)
                if (e.kind() == io::ErrorKind::PermissionDenied
                    || hub_platform::is_file_in_use(&e))
                    && tries < 50 =>
            {
                tries += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            other => return other,
        }
    }
}

/// Downloads `alweice-web.tar.gz` and `SHA256SUMS` of `version` into `work` (made anew, removed
/// afterwards), checks the archive and unpacks it into `to`, which must be missing or empty.
pub fn fetch(version: &str, work: &Path, to: &Path) -> Result<(), String> {
    remove_any(work).map_err(|e| format!("{}: {e}", work.display()))?;
    fs::create_dir_all(work).map_err(|e| format!("{}: {e}", work.display()))?;
    let result = (|| {
        let sums_file = work.join(release::SUMS_FILE);
        let archive = work.join(ARCHIVE);
        release::download(version, release::SUMS_FILE, &sums_file).map_err(|e| e.to_string())?;
        release::download(version, ARCHIVE, &archive).map_err(|e| e.to_string())?;
        let text =
            fs::read_to_string(&sums_file).map_err(|e| format!("{}: {e}", sums_file.display()))?;
        let sums = release::parse_sha256sums(&text).map_err(|e| e.to_string())?;
        release::verify(&archive, ARCHIVE, &sums).map_err(|e| e.to_string())?;
        release::extract_web(&archive, to).map_err(|e| e.to_string())
    })();
    let _ = remove_any(work);
    result
}

/// What `web install` did.
#[derive(Debug, PartialEq, Eq)]
pub enum Installed {
    Now,
    Already,
}

/// `web install` after the lock is taken (also `install --with-web`, which holds it already).
pub fn install_locked(ctx: &Ctx) -> Result<Installed, String> {
    let version = version::current();
    if let Some((_, info)) = manage::running_core(ctx)
        && info.version != version
    {
        return Err(
            "This CLI and the running core are different versions; run alweice-hub restart first."
                .to_string(),
        );
    }
    // A stopped core of another version would serve this web app at its next start.
    if let Some(installed) = crate::install::installed_version(&ctx.data_dir)
        && installed != version
    {
        return Err(format!(
            "This CLI is {version} but the installed Alweice Hub is {installed}; use the installed \
             alweice-hub, or run the install command again first."
        ));
    }
    if paths::installed_web(&ctx.data_dir).1.as_deref() == Some(version.as_str()) {
        return Ok(Installed::Already);
    }
    let web = paths::installed_web_dir(&ctx.data_dir);
    let new = sibling(&web, ".new");
    let old = sibling(&web, ".old");
    let failed = |what: &Path, e: io::Error| format!("{}: {e}", what.display());
    remove_any(&new).map_err(|e| failed(&new, e))?;
    fetch(&version, &sibling(&web, ".download"), &new)?;
    remove_any(&old).map_err(|e| failed(&old, e))?;
    let had_web = web.exists();
    if had_web {
        rename_retry(&web, &old).map_err(|e| failed(&web, e))?;
    }
    if let Err(e) = rename_retry(&new, &web) {
        if had_web {
            let _ = rename_retry(&old, &web);
        }
        let _ = remove_any(&new);
        return Err(failed(&new, e));
    }
    let _ = remove_any(&old);
    Ok(Installed::Now)
}

/// `http://127.0.0.1:<port>/`: the running core's port, otherwise the setting.
pub fn url(ctx: &Ctx) -> String {
    let port = match manage::running_core(ctx) {
        Some((core, _)) => core.port,
        None => config::load(&ctx.data_dir).unwrap_or_default().port,
    };
    manage::url(port)
}

fn install(ctx: &Ctx) -> ExitCode {
    let exe = paths::installed_exe(&ctx.data_dir);
    if !exe.is_file() {
        eprintln!(
            "Install Alweice Hub first: {} does not exist.",
            exe.display()
        );
        return ExitCode::FAILURE;
    }
    let _lock = match lock(ctx) {
        Ok(l) => l,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };
    match install_locked(ctx) {
        Ok(Installed::Already) => {
            println!("Web app is already installed.");
            ExitCode::SUCCESS
        }
        Ok(Installed::Now) => {
            println!("Web app installed: {}", url(ctx));
            println!("{PASSWORD_HINT}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn uninstall(ctx: &Ctx) -> ExitCode {
    // Nothing installed: do not make the data folder just to take the lock.
    if !ctx.data_dir.exists() {
        println!("Web app is not installed.");
        return ExitCode::SUCCESS;
    }
    let _lock = match lock(ctx) {
        Ok(l) => l,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };
    let web = paths::installed_web_dir(&ctx.data_dir);
    if !web.exists() {
        println!("Web app is not installed.");
        return ExitCode::SUCCESS;
    }
    let old = sibling(&web, ".old");
    let removed = remove_any(&old).and_then(|()| rename_retry(&web, &old));
    if let Err(e) = removed {
        eprintln!("Could not remove the web app: {}: {e}", web.display());
        return ExitCode::FAILURE;
    }
    // Out of the core's way already; a file the core still has open goes with the next try.
    let _ = remove_any(&old);
    println!("Web app removed.");
    ExitCode::SUCCESS
}
