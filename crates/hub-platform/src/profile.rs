//! bash reads only the first of `.bash_profile`, `.bash_login` and `.profile` that exists.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub(crate) const MARKER: &str = "# added by Alweice Hub";

const ALWAYS: [&str; 2] = [".profile", ".bashrc"];
const IF_PRESENT: [&str; 3] = [".bash_profile", ".bash_login", ".zshenv"];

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

pub(crate) fn env_contents(bin: &Path) -> String {
    let bin = in_double_quotes(&bin.to_string_lossy());
    format!("case \":$PATH:\" in *\":{bin}:\"*) ;; *) export PATH=\"{bin}:$PATH\" ;; esac\n")
}

pub(crate) fn line(data_dir: &Path) -> String {
    format!(
        ". \"{}\" {MARKER}",
        in_double_quotes(&env_file(data_dir).to_string_lossy())
    )
}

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

pub(crate) fn contains(bin: &Path, data_dir: &Path, home: &Path) -> bool {
    read_or_empty(&env_file(data_dir)).is_ok_and(|t| t == env_contents(bin))
        && read_or_empty(&home.join(".profile")).is_ok_and(|t| has_line(&t, &line(data_dir)))
}

#[cfg(test)]
mod tests;
