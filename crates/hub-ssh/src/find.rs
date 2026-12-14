use std::ffi::OsStr;
use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests;

/// `name` (`ssh`, `ssh-keygen`) in `openssh_dir` when it is there, otherwise on `path_env`.
/// Windows passes its system OpenSSH folder: a Git Bash PATH puts Git's own MSYS ssh first,
/// whose messages and behavior differ from the one the core sees when started from Explorer.
pub(crate) fn find_program(
    name: &str,
    openssh_dir: Option<&Path>,
    path_env: Option<&OsStr>,
) -> Option<PathBuf> {
    openssh_dir
        .and_then(|dir| hub_platform::find_executable(name, Some(dir.as_os_str())))
        .or_else(|| hub_platform::find_executable(name, path_env))
}
