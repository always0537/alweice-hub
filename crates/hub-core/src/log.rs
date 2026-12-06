//! `<dataDir>/logs/hub.log`: one line per event, `<time> <scope>: <text>`.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use hub_platform::Platform;

use crate::{paths, time};

/// Appends one line to `hub.log` and echoes it to stderr. Failures are ignored: `alweice-hubw`
/// has no stderr, and logging must never stop the hub.
pub fn append(platform: &Platform, scope: &str, line: &str) {
    match paths::data_dir(platform) {
        Ok(dir) => append_in(&dir, scope, line),
        Err(_) => {
            let _ = writeln!(std::io::stderr(), "{scope}: {line}");
        }
    }
}

/// `append` for a known data directory.
pub fn append_in(data_dir: &Path, scope: &str, line: &str) {
    let _ = writeln!(std::io::stderr(), "{scope}: {line}");
    write_in(data_dir, scope, line);
}

/// `append_in` without the echo to stderr, for commands whose output must not change.
pub fn write_in(data_dir: &Path, scope: &str, line: &str) {
    let file = paths::log_file_in(data_dir);
    if let Some(dir) = file.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&file) {
        let _ = writeln!(f, "{} {scope}: {line}", time::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_platform::FakeState;
    use std::path::PathBuf;

    #[test]
    fn appends_lines_with_time_and_scope() {
        let dir = tempfile::tempdir().unwrap();
        let platform = Platform::fake(
            FakeState::new(PathBuf::from("home")).with_data_dir(dir.path().to_path_buf()),
        );
        append(&platform, "cli", "first");
        append(&platform, "cli", "second");
        let text = fs::read_to_string(paths::log_file(&platform).unwrap()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        for (line, want) in lines.iter().zip(["first", "second"]) {
            let (stamp, rest) = line.split_once(' ').unwrap();
            assert!(time::parse_time(stamp).is_some(), "{line}");
            assert_eq!(rest, format!("cli: {want}"));
        }
    }
}
