//! `cargo xtask render-scripts`: the install scripts of a release, from the templates in
//! `scripts/` (`install.ps1.in`, `install.sh.in`).
//!
//! The templates hold `@VERSION@`, `@BASE@` and, as their last line, `@MAIN@`. `@MAIN@` becomes
//! the call of the main function, or an empty line with `--no-main`, which only the tests use to
//! load the functions alone. A rendered script holds no test switch.

use std::fs;
use std::path::{Path, PathBuf};

use crate::{repo_root, version};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Script {
    Ps1,
    Sh,
}

pub const SCRIPTS: [Script; 2] = [Script::Ps1, Script::Sh];

const PLACEHOLDERS: [&str; 3] = ["@VERSION@", "@BASE@", "@MAIN@"];

impl Script {
    pub fn name(self) -> &'static str {
        match self {
            Script::Ps1 => "install.ps1",
            Script::Sh => "install.sh",
        }
    }

    fn template(self) -> PathBuf {
        repo_root()
            .join("scripts")
            .join(format!("{}.in", self.name()))
    }

    fn main_call(self) -> &'static str {
        match self {
            Script::Ps1 => "Install-AlweiceHub",
            Script::Sh => "main \"$@\"",
        }
    }
}

/// Whether `text` still holds an `@NAME@` placeholder (capital letters, digits, `_`).
fn leftover_placeholder(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while let Some(start) = text[i..].find('@').map(|p| p + i) {
        let mut end = start + 1;
        while end < bytes.len()
            && (bytes[end].is_ascii_uppercase()
                || bytes[end].is_ascii_digit()
                || bytes[end] == b'_')
        {
            end += 1;
        }
        if end > start + 1 && end < bytes.len() && bytes[end] == b'@' {
            return Some(&text[start..=end]);
        }
        i = start + 1;
    }
    None
}

/// Checks a download base: an `http(s)://` address that fits inside the scripts' quotes.
fn check_base(base: &str) -> Result<&str, String> {
    let base = base.trim_end_matches('/');
    let rest = base
        .strip_prefix("https://")
        .or_else(|| base.strip_prefix("http://"))
        .ok_or_else(|| format!("--base {base} is not an http(s):// address"))?;
    if rest.is_empty()
        || base
            .chars()
            .any(|c| c.is_whitespace() || "'\"`$\\".contains(c))
    {
        return Err(format!("--base {base} is not a usable address"));
    }
    Ok(base)
}

/// Fills a template. Fails when a placeholder is missing, `@MAIN@` is not the last line, or an
/// unknown `@...@` is left.
pub fn render(
    template: &str,
    script: Script,
    version: &str,
    base: &str,
    with_main: bool,
) -> Result<String, String> {
    version::check_arg(version)?;
    let base = check_base(base)?;
    let template = template.replace("\r\n", "\n");
    for placeholder in PLACEHOLDERS {
        if !template.contains(placeholder) {
            return Err(format!("{}: no {placeholder}", script.name()));
        }
    }
    let body = template.trim_end_matches('\n');
    let Some(body) = body.strip_suffix("@MAIN@") else {
        return Err(format!("{}: @MAIN@ is not the last line", script.name()));
    };
    if !body.is_empty() && !body.ends_with('\n') {
        return Err(format!(
            "{}: @MAIN@ is not a line of its own",
            script.name()
        ));
    }
    if body.contains("@MAIN@") {
        return Err(format!("{}: @MAIN@ appears more than once", script.name()));
    }
    let main = if with_main { script.main_call() } else { "" };
    let out = format!(
        "{}{main}\n",
        body.replace("@VERSION@", version).replace("@BASE@", base)
    );
    if let Some(unknown) = leftover_placeholder(&out) {
        return Err(format!("{}: unknown placeholder {unknown}", script.name()));
    }
    Ok(out)
}

/// Renders both scripts into `out`.
pub fn render_to(version: &str, base: &str, out: &Path, with_main: bool) -> Result<(), String> {
    fs::create_dir_all(out).map_err(|e| format!("Cannot create {}: {e}", out.display()))?;
    for script in SCRIPTS {
        let path = script.template();
        let template = fs::read_to_string(&path)
            .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        let text = render(&template, script, version, base, with_main)?;
        let target = out.join(script.name());
        fs::write(&target, text).map_err(|e| format!("Cannot write {}: {e}", target.display()))?;
        println!("{}", target.display());
    }
    Ok(())
}

pub const USAGE: &str =
    "Usage: cargo xtask render-scripts --version <x.y.z> --base <url> --out <folder> [--no-main]";

fn parse_args(args: &[String]) -> Result<(String, String, PathBuf, bool), String> {
    let mut version = None;
    let mut base = None;
    let mut out = None;
    let mut with_main = true;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--version" => version = it.next().cloned(),
            "--base" => base = it.next().cloned(),
            "--out" => out = it.next().map(PathBuf::from),
            "--no-main" => with_main = false,
            other => return Err(format!("Unexpected argument {other}\n{USAGE}")),
        }
    }
    match (version, base, out) {
        (Some(v), Some(b), Some(o)) => Ok((v, b, o, with_main)),
        _ => Err(USAGE.to_string()),
    }
}

pub fn run(args: &[String]) -> bool {
    let result = parse_args(args)
        .and_then(|(version, base, out, with_main)| render_to(&version, &base, &out, with_main));
    match result {
        Ok(()) => true,
        Err(e) => {
            eprintln!("render-scripts: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests;
