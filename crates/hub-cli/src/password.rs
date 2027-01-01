use std::io::{self, BufRead, IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;

use hub_core::auth::{check_new_password, set_password};
use hub_core::store;
use hub_platform::Platform;

use crate::paths;

fn read_entry(stdin: &mut impl BufRead) -> io::Result<String> {
    let mut line = String::new();
    stdin.read_line(&mut line)?;
    let trimmed = line.strip_suffix('\n').unwrap_or(&line);
    let trimmed = trimmed.strip_suffix('\r').unwrap_or(trimmed);
    Ok(trimmed.to_string())
}

fn read_secret(prompt: &str, stdin: &mut impl BufRead) -> io::Result<String> {
    if io::stdin().is_terminal() {
        return rpassword::prompt_password(prompt);
    }
    eprint!("{prompt}");
    let _ = io::stderr().flush();
    let entry = read_entry(stdin)?;
    eprintln!();
    Ok(entry)
}

fn set_in(
    data_dir: &Path,
    platform: &dyn Platform,
    mut read: impl FnMut(&str) -> io::Result<String>,
) -> Result<(), String> {
    platform
        .create_private_dir(data_dir)
        .map_err(|e| format!("Cannot create the data folder {}: {e}", data_dir.display()))?;
    let mut conn = store::open(data_dir).map_err(|e| e.to_string())?;
    let (first, second) = read("Password: ")
        .and_then(|first| Ok((first, read("Repeat password: ")?)))
        .map_err(|e| format!("Cannot read the password: {e}"))?;
    check_new_password(&first, &second)?;
    set_password(&mut conn, &first).map_err(|e| e.to_string())
}

pub fn set() -> ExitCode {
    let platform = hub_platform::native();
    let data_dir = match paths::data_dir(&*platform) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let mut stdin = io::stdin().lock();
    match set_in(&data_dir, &*platform, |prompt| {
        read_secret(prompt, &mut stdin)
    }) {
        Ok(()) => {
            println!("Password set.");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
