//! `alweice-hub update`: asks for the latest release, downloads this platform's executable (and
//! the web app archive when the web app is installed) into `<data folder>/update/`, checks the
//! release signature with the built-in public key and every file's SHA-256, and only then runs the
//! downloaded executable's `install --update`, which swaps itself in, restarts the core and puts
//! everything back when that fails (ADR-03-3). This process never swaps anything itself: the old
//! `update` only talks to the new `install` through `--update` and `--web-archive`.
//!
//! It holds `install.lock` from before it asks for the latest version until it has removed
//! `update/`; `install --update` does not take the lock, because its parent holds it
//! (ADR-03-6). Only the installed executable runs it, so the key releases are checked with is
//! always the installed version's. It does not use the core's crate (AGENTS.md rule 9): what it
//! needs is in `hub_client` and this crate.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use hub_client::release::{self, ReleaseError};
use hub_client::version::Version;

use crate::autostart::Ctx;
use crate::web::{self, ARCHIVE, remove_any, rename_retry};
use crate::{install, paths, version};

const NOT_INSTALLED: &str = "Alweice Hub is not installed. Install it with the command in the \
                             README: https://github.com/always0537/alweice-hub#install";
const VERSION_MISSING: &str = "bin/VERSION is missing; run the install command again.";
const KEY_HINT: &str = "If the signing key was changed recently, run the install command again.";

/// The executable's name in `update/` and `bin/`.
const EXE_NAME: &str = "alweice-hub";

/// Where the new version is downloaded to: `<data folder>/update`.
fn update_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("update")
}

/// Why step 5 or 6 failed: the step (`download`, `verify`, `install`) and the reason.
struct Failure {
    step: &'static str,
    reason: String,
    /// The release signature did not verify: the key hint follows.
    signature: bool,
}

impl Failure {
    fn new(step: &'static str, reason: String) -> Failure {
        Failure {
            step,
            reason,
            signature: false,
        }
    }

    fn io<'a>(step: &'static str, path: &'a Path) -> impl FnOnce(io::Error) -> Failure + 'a {
        move |e| Failure::new(step, format!("{}: {e}", path.display()))
    }
}

impl From<ReleaseError> for Failure {
    fn from(e: ReleaseError) -> Failure {
        let step = match e {
            ReleaseError::Signature(_)
            | ReleaseError::Sums(_)
            | ReleaseError::NotListed(_)
            | ReleaseError::Mismatch(_) => "verify",
            _ => "download",
        };
        Failure {
            step,
            signature: matches!(e, ReleaseError::Signature(_)),
            reason: e.to_string(),
        }
    }
}

fn print_failure(ctx: &Ctx, f: &Failure) -> ExitCode {
    eprintln!(
        "Update failed at {}: {}. Log: {}",
        f.step,
        f.reason.trim_end_matches('.'),
        paths::log_file(&ctx.data_dir).display()
    );
    if f.signature {
        eprintln!("{KEY_HINT}");
    }
    ExitCode::FAILURE
}

/// Whether `a` and `b` are the same file: both resolve, to the same path.
fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

pub fn run(ctx: &Ctx) -> ExitCode {
    // 1. Only the installed executable: its built-in key is what releases are checked with.
    // Before the lock, which would make the data folder.
    let installed = paths::installed_exe(&ctx.data_dir);
    if !installed.is_file() {
        eprintln!("{NOT_INSTALLED}");
        return ExitCode::FAILURE;
    }
    let me = std::env::current_exe();
    if !me.as_deref().is_ok_and(|me| same_file(me, &installed)) {
        eprintln!(
            "Run the installed alweice-hub instead: {}",
            installed.display()
        );
        return ExitCode::FAILURE;
    }

    // 2. Held until this function returns, through `install --update`.
    let _lock = match web::lock(ctx) {
        Ok(lock) => lock,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };

    // 3. Only a hint of which version to fetch; the signature decides what is trusted.
    let latest = match release::latest_version() {
        Ok(v) => v,
        Err(e) => {
            eprintln!(
                "Could not check for a new version: {}",
                e.to_string().trim_end_matches('.')
            );
            return ExitCode::FAILURE;
        }
    };

    // 4. Never to an older version, and nothing to do for the same one.
    let Some(current) = install::installed_version(&ctx.data_dir)
        .as_deref()
        .and_then(Version::parse)
    else {
        eprintln!("{VERSION_MISSING}");
        return ExitCode::FAILURE;
    };
    if latest == current {
        println!("Alweice Hub {current} is up to date.");
        return ExitCode::SUCCESS;
    }
    if latest < current {
        println!("Alweice Hub {current} is newer than the latest release {latest}; nothing to do.");
        return ExitCode::SUCCESS;
    }

    // 5. and 6.
    let Some(asset) = hub_platform::release_asset_name() else {
        return print_failure(
            ctx,
            &Failure::new("download", "no release for this platform".to_string()),
        );
    };
    let dir = update_dir(&ctx.data_dir);
    let result = download_and_install(ctx, &latest, asset, &dir);
    // 7. One that cannot be removed now is removed by the next update's step 5.
    let _ = remove_any(&dir);
    match result {
        Ok(code) => code,
        Err(f) => print_failure(ctx, &f),
    }
}

/// Steps 5 and 6: downloads and checks `version` into `dir` (made anew), then runs the new
/// `install --update` and returns its exit code. `dir` is the caller's to remove.
fn download_and_install(
    ctx: &Ctx,
    version: &Version,
    asset: &str,
    dir: &Path,
) -> Result<ExitCode, Failure> {
    remove_any(dir).map_err(Failure::io("download", dir))?;
    std::fs::create_dir_all(dir).map_err(Failure::io("download", dir))?;

    let web = paths::installed_web_dir(&ctx.data_dir).exists();
    let mut required = vec![asset];
    if web {
        required.push(ARCHIVE);
    }
    // A test build's sidecar files travel with the new executable when the Release has them
    // (none in a release build).
    let optional: Vec<String> = version::sidecar_names(Path::new(asset))
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let optional: Vec<&str> = optional.iter().map(String::as_str).collect();
    release::download_verified(version, &required, &optional, dir)?;

    // Under the executable's own name: the new version reads only sidecars named after itself.
    let downloaded = dir.join(asset);
    let exe = dir.join(format!("{EXE_NAME}{}", std::env::consts::EXE_SUFFIX));
    for (from, to) in version::sidecar_names(&downloaded)
        .into_iter()
        .zip(version::sidecar_names(&exe))
    {
        if from.is_file() {
            rename_retry(&from, &to).map_err(Failure::io("download", &from))?;
        }
    }
    rename_retry(&downloaded, &exe).map_err(Failure::io("download", &downloaded))?;
    hub_platform::make_executable(&exe).map_err(Failure::io("download", &exe))?;

    // 6. Only these two options: they are all an older `update` and a newer `install` share.
    let mut cmd = Command::new(&exe);
    cmd.args(["install", "--update"]);
    if web {
        cmd.arg("--web-archive").arg(dir.join(ARCHIVE));
    }
    let status = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(Failure::io("install", &exe))?;
    Ok(status
        .code()
        .and_then(|c| u8::try_from(c).ok())
        .map_or(ExitCode::FAILURE, ExitCode::from))
}
