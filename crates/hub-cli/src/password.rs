use std::io::{self, BufRead, IsTerminal, Write};
use std::process::ExitCode;

use hub_core::auth::{check_new_password, set_password};
use hub_core::store;

use crate::paths;

fn read_secret(prompt: &str, stdin: &mut impl BufRead) -> io::Result<String> {
    if io::stdin().is_terminal() {
        return rpassword::prompt_password(prompt);
    }
    eprint!("{prompt}");
    let _ = io::stderr().flush();
    let mut line = String::new();
    stdin.read_line(&mut line)?;
    eprintln!();
    let trimmed = line.strip_suffix('\n').unwrap_or(&line);
    let trimmed = trimmed.strip_suffix('\r').unwrap_or(trimmed);
    Ok(trimmed.to_string())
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
    if let Err(e) = platform.create_private_dir(&data_dir) {
        eprintln!("Cannot create the data folder {}: {e}", data_dir.display());
        return ExitCode::FAILURE;
    }
    let mut conn = match store::open(&data_dir) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };

    let mut stdin = io::stdin().lock();
    let entries = read_secret("Password: ", &mut stdin)
        .and_then(|first| Ok((first, read_secret("Repeat password: ", &mut stdin)?)));
    let (first, second) = match entries {
        Ok(e) => e,
        Err(e) => {
            eprintln!("Cannot read the password: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(message) = check_new_password(&first, &second) {
        eprintln!("{message}");
        return ExitCode::FAILURE;
    }
    match set_password(&mut conn, &first) {
        Ok(()) => {
            println!("Password set.");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
