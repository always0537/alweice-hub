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

#[cfg(any(test, feature = "fake", target_os = "linux"))]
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

#[cfg(test)]
mod tests {
    use super::*;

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
