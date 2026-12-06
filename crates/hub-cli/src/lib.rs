use hub_core::VERSION;

fn usage() -> String {
    format!(
        "Alweice Hub {VERSION}\n\nUsage: alweice-hub <command>\n\n  version           Print the version\n"
    )
}

pub fn main_with(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("version") => {
            println!("{VERSION}");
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

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> i32 {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        main_with(&args)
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
