//! Linux: the user's PATH for new login shells. `<data folder>/env` adds `<bin>` to PATH once,
//! and one marked line at the end of the shell start files sources it:
//!
//! ```text
//! . "<data folder>/env" # added by Alweice Hub
//! ```
//!
//! `~/.profile` and `~/.bashrc` always get it (created when missing); `~/.bash_profile`,
//! `~/.bash_login` and `~/.zshenv` only when they exist (bash reads only the first of
//! `.bash_profile`, `.bash_login`, `.profile` that exists). Whether it was added is whether the
//! whole line is there, so another data folder's line is another line. Removing deletes only
//! lines equal to it, and the `env` file.
//!
//! Plain file work, so it is compiled (and tested) on every OS; only Linux uses it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub(crate) const MARKER: &str = "# added by Alweice Hub";

/// Start files that always get the line.
const ALWAYS: [&str; 2] = [".profile", ".bashrc"];
/// Start files that get it only when they exist.
const IF_PRESENT: [&str; 3] = [".bash_profile", ".bash_login", ".zshenv"];

/// `text` for inside double quotes in sh: `\`, `"`, `$` and `` ` `` escaped.
fn in_double_quotes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | '"' | '$' | '`') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

pub(crate) fn env_file(data_dir: &Path) -> PathBuf {
    data_dir.join("env")
}

/// What `env` holds: adds `bin` in front of PATH unless it is already in it.
pub(crate) fn env_contents(bin: &Path) -> String {
    let bin = in_double_quotes(&bin.to_string_lossy());
    format!("case \":$PATH:\" in *\":{bin}:\"*) ;; *) export PATH=\"{bin}:$PATH\" ;; esac\n")
}

/// The marked line, without a line end.
pub(crate) fn line(data_dir: &Path) -> String {
    format!(
        ". \"{}\" {MARKER}",
        in_double_quotes(&env_file(data_dir).to_string_lossy())
    )
}

/// The start files to look at: the two that always get the line, and the others that exist.
fn start_files(home: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = ALWAYS.iter().map(|n| home.join(n)).collect();
    files.extend(
        IF_PRESENT
            .iter()
            .map(|n| home.join(n))
            .filter(|p| p.is_file()),
    );
    files
}

fn read_or_empty(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

fn has_line(text: &str, wanted: &str) -> bool {
    text.lines().any(|l| l.trim_end_matches('\r') == wanted)
}

/// Writes `env` and adds the line where it is missing. `Ok(true)` when anything changed.
pub(crate) fn add(bin: &Path, data_dir: &Path, home: &Path) -> io::Result<bool> {
    let mut changed = false;
    let env = env_file(data_dir);
    let contents = env_contents(bin);
    if read_or_empty(&env)? != contents {
        fs::create_dir_all(data_dir)?;
        fs::write(&env, &contents)?;
        changed = true;
    }
    let wanted = line(data_dir);
    for file in start_files(home) {
        let mut text = read_or_empty(&file)?;
        if has_line(&text, &wanted) {
            continue;
        }
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&wanted);
        text.push('\n');
        fs::write(&file, text)?;
        changed = true;
    }
    Ok(changed)
}

/// Deletes the lines equal to this folder's line from every start file, and `env`.
pub(crate) fn remove(data_dir: &Path, home: &Path) -> io::Result<()> {
    let wanted = line(data_dir);
    for name in ALWAYS.iter().chain(IF_PRESENT.iter()) {
        let file = home.join(name);
        let text = match fs::read_to_string(&file) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if !has_line(&text, &wanted) {
            continue;
        }
        let kept: String = text
            .split_inclusive('\n')
            .filter(|l| l.trim_end_matches('\n').trim_end_matches('\r') != wanted)
            .collect();
        fs::write(&file, kept)?;
    }
    match fs::remove_file(env_file(data_dir)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// `env` is there for `bin` and `~/.profile` has the line.
pub(crate) fn contains(bin: &Path, data_dir: &Path, home: &Path) -> bool {
    read_or_empty(&env_file(data_dir)).is_ok_and(|t| t == env_contents(bin))
        && read_or_empty(&home.join(".profile")).is_ok_and(|t| has_line(&t, &line(data_dir)))
}

#[cfg(test)]
mod tests;
