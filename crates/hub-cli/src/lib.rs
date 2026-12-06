use std::sync::Arc;

use hub_core::version;
use hub_platform::Platform;

fn usage() -> String {
    format!(
        "Alweice Hub {}\n\nUsage: alweice-hub <command>\n\n  version           Print the version\n",
        version()
    )
}

/// The shared entry point of `alweice-hub` and `alweice-hubw`; returns the exit code.
pub fn main_with(args: &[String], _platform: Arc<Platform>) -> i32 {
    match args.first().map(String::as_str) {
        Some("version") => {
            println!("{}", version());
            0
        }
        None | Some("--help") => {
            print!("{}", usage());
            0
        }
        Some(other) => {
            eprintln!("Unknown command {other}\n");
            eprint!("{}", usage());
            1
        }
    }
}

pub fn main() -> ! {
    let platform = Arc::new(Platform::native());
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    std::process::exit(main_with(&args, platform))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_platform::FakeState;
    use std::path::PathBuf;

    fn run(args: &[&str]) -> i32 {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let platform = Arc::new(Platform::fake(FakeState::new(PathBuf::from("home"))));
        main_with(&args, platform)
    }

    #[test]
    fn version_returns_zero() {
        assert_eq!(run(&["version"]), 0);
    }

    #[test]
    fn help_returns_zero() {
        assert_eq!(run(&["--help"]), 0);
    }

    #[test]
    fn unknown_command_returns_one() {
        assert_eq!(run(&["nope"]), 1);
    }
}
