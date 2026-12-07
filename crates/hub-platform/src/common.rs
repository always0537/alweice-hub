//! Helpers shared by more than one implementation.

use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use crate::DEFAULT_PORT;

/// The port of a trailing `--port <n>`, otherwise `DEFAULT_PORT`.
pub(crate) fn port_from_argv(argv: &[String]) -> u16 {
    match argv {
        [.., flag, port] if flag == "--port" => port.parse().unwrap_or(DEFAULT_PORT),
        _ => DEFAULT_PORT,
    }
}

pub(crate) fn loopback(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

/// Connect errors reported as `TimedOut`/`ConnectionRefused` whatever the OS calls them.
pub(crate) fn normalize_connect_error(e: io::Error) -> io::Error {
    match e.kind() {
        io::ErrorKind::WouldBlock => io::Error::new(io::ErrorKind::TimedOut, e),
        _ => e,
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn connect_std(
    port: u16,
    timeout: std::time::Duration,
) -> io::Result<std::net::TcpStream> {
    std::net::TcpStream::connect_timeout(&loopback(port), timeout).map_err(normalize_connect_error)
}

/// Searches each directory for the first of `names`, skipping excluded directories, empty
/// entries and directories that do not exist. `same_dir` compares two directories.
pub(crate) fn find_in_dirs(
    dirs: impl IntoIterator<Item = PathBuf>,
    names: &[&str],
    exclude_dirs: &[PathBuf],
    same_dir: fn(&Path, &Path) -> bool,
) -> Option<PathBuf> {
    dirs.into_iter()
        .filter(|dir| !dir.as_os_str().is_empty())
        .filter(|dir| !exclude_dirs.iter().any(|ex| same_dir(dir, ex)))
        .find_map(|dir| {
            names
                .iter()
                .map(|name| dir.join(name))
                .find(|candidate| candidate.is_file())
        })
}

/// The directory as a string without trailing separators.
pub(crate) fn trimmed_dir(p: &Path) -> String {
    let s = p.to_string_lossy();
    let trimmed = s.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        s.into_owned()
    } else {
        trimmed.to_string()
    }
}

/// A PATH entry cannot hold `;` (the separator has no escape) and is not empty.
#[cfg(any(windows, test, feature = "fake"))]
pub(crate) fn fits_path_entry(dir: &str) -> bool {
    !dir.is_empty() && !dir.contains(';')
}

/// Whether two entries of a Windows PATH value name the same directory: case-insensitive, ignoring
/// trailing `\` or `/`. The text is compared as written; `%VAR%` is not expanded.
#[cfg(any(windows, test, feature = "fake"))]
fn same_path_entry(a: &str, b: &str) -> bool {
    let normal = |s: &str| s.trim_end_matches(['\\', '/']).to_lowercase();
    !a.is_empty() && normal(a) == normal(b)
}

/// `raw` (a PATH value, `;`-separated) with `dir` appended; `None` when an equal entry is there.
/// The rest of `raw`, empty entries included, stays as it is.
#[cfg(any(windows, test, feature = "fake"))]
pub(crate) fn add_entry(raw: &str, dir: &str) -> Option<String> {
    if raw.split(';').any(|e| same_path_entry(e, dir)) {
        return None;
    }
    Some(if raw.is_empty() || raw.ends_with(';') {
        format!("{raw}{dir}")
    } else {
        format!("{raw};{dir}")
    })
}

/// `raw` without the entries equal to `dir`; `None` when there is none.
#[cfg(any(windows, test, feature = "fake"))]
pub(crate) fn remove_entry(raw: &str, dir: &str) -> Option<String> {
    let entries: Vec<&str> = raw.split(';').collect();
    let kept: Vec<&str> = entries
        .iter()
        .copied()
        .filter(|e| !same_path_entry(e, dir))
        .collect();
    (kept.len() != entries.len()).then(|| kept.join(";"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_separator_does_not_fit() {
        assert!(fits_path_entry(r"C:\a\bin"));
        assert!(!fits_path_entry(r"C:\a;b\bin"));
        assert!(!fits_path_entry(""));
    }

    #[test]
    fn add_to_empty_is_the_dir() {
        assert_eq!(add_entry("", r"C:\a\bin").as_deref(), Some(r"C:\a\bin"));
    }

    #[test]
    fn add_appends_after_a_separator() {
        assert_eq!(
            add_entry(r"C:\x;C:\y", r"C:\a\bin").as_deref(),
            Some(r"C:\x;C:\y;C:\a\bin")
        );
        assert_eq!(
            add_entry(r"C:\x;", r"C:\a\bin").as_deref(),
            Some(r"C:\x;C:\a\bin")
        );
    }

    #[test]
    fn add_skips_an_equal_entry() {
        assert_eq!(add_entry(r"C:\x;c:\A\BIN\;C:\y", r"C:\a\bin"), None);
        assert_eq!(add_entry(r"C:\a\bin", r"C:\a\bin\"), None);
    }

    #[test]
    fn add_keeps_variables_and_empty_entries() {
        assert_eq!(
            add_entry(r"%USERPROFILE%\bin;;C:\x", r"C:\a\bin").as_deref(),
            Some(r"%USERPROFILE%\bin;;C:\x;C:\a\bin")
        );
    }

    #[test]
    fn remove_only_the_equal_entry() {
        assert_eq!(
            remove_entry(r"C:\a;C:\a\bin;;%USERPROFILE%\bin;C:\A\BIN\", r"C:\a\bin").as_deref(),
            Some(r"C:\a;;%USERPROFILE%\bin")
        );
        assert_eq!(remove_entry(r"C:\a\bin;C:\b", r"C:\a").as_deref(), None);
    }

    #[test]
    fn remove_the_only_entry() {
        assert_eq!(remove_entry(r"C:\a\bin", r"C:\a\bin").as_deref(), Some(""));
    }

    #[test]
    fn remove_missing_is_none() {
        assert_eq!(remove_entry(r"C:\x;;C:\y", r"C:\a\bin"), None);
        assert_eq!(remove_entry("", r"C:\a\bin"), None);
    }

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn port_from_trailing_flag() {
        assert_eq!(port_from_argv(&argv(&["x", "run", "--port", "7801"])), 7801);
    }

    #[test]
    fn port_defaults_without_flag() {
        assert_eq!(port_from_argv(&argv(&["x", "run"])), DEFAULT_PORT);
        assert_eq!(port_from_argv(&[]), DEFAULT_PORT);
    }

    #[test]
    fn port_defaults_when_not_a_number() {
        assert_eq!(port_from_argv(&argv(&["x", "--port", "abc"])), DEFAULT_PORT);
    }

    #[test]
    fn trimmed_dir_drops_trailing_separators() {
        assert_eq!(trimmed_dir(Path::new("a/b/")), "a/b");
        assert_eq!(trimmed_dir(Path::new("/")), "/");
    }
}
