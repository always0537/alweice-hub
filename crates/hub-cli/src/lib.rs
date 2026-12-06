use std::sync::Arc;

use hub_core::{paths, version};
use hub_platform::Platform;

mod args;
mod autostart;
mod common;
mod desktop;
mod out;
mod run;
mod start;
mod status;

pub use args::{Args, Command, parse_args, usage};

use out::{err, err_raw, out, out_raw};

async fn stop(platform: &Platform, port: u16) -> i32 {
    let result = hub_core::stop_core(port, platform).await;
    if result.ok {
        out(&result.message);
        0
    } else {
        err(&result.message);
        1
    }
}

async fn cli(argv: &[String], platform: Arc<Platform>) -> i32 {
    // Without a data folder there is no desktop.json to read; help and version still work.
    let data_dir = paths::data_dir(&platform);
    let is_run = argv.first().is_some_and(|a| a == "run");
    if let Ok(dir) = &data_dir
        && let Some(code) = desktop::refuse_if_desktop(&platform, dir, is_run)
    {
        return code;
    }
    let args = match parse_args(argv) {
        Ok(args) => args,
        Err(message) => {
            err_raw(&format!("{message}\n\n{}", usage()));
            return 1;
        }
    };
    let data_dir = match (args.command, data_dir) {
        (Command::Help | Command::Version, _) => Default::default(),
        (_, Ok(dir)) => dir,
        (_, Err(e)) => {
            err(&format!("Cannot find the data folder: {e}"));
            return 1;
        }
    };
    match args.command {
        Command::Help => {
            out_raw(&usage());
            0
        }
        Command::Version => {
            out(version());
            0
        }
        Command::Status => status::status(&platform, &data_dir, args.port, args.json).await,
        Command::Start => start::start(&platform, &data_dir, args.port).await,
        Command::Stop => stop(&platform, args.port).await,
        Command::Restart => {
            let code = stop(&platform, args.port).await;
            if code != 0 {
                return code;
            }
            start::start(&platform, &data_dir, args.port).await
        }
        Command::Autostart(on) => {
            let result = if on {
                autostart::autostart_on(&platform, &data_dir, args.port)
            } else {
                autostart::autostart_off(&platform, &data_dir)
            };
            match result {
                Ok(message) => {
                    out(&message);
                    0
                }
                Err(message) => {
                    err(&message);
                    1
                }
            }
        }
        Command::Run => {
            run::run(
                platform,
                data_dir,
                args.port,
                common::update_check_enabled(),
            )
            .await
        }
    }
}

/// The shared entry point of `alweice-hub` and `alweice-hubw`; returns the exit code. Runs on
/// the runtime `main` entered, or on a new one.
pub fn main_with(args: &[String], platform: Arc<Platform>) -> i32 {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => handle.block_on(cli(args, platform)),
        Err(_) => match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt.block_on(cli(args, platform)),
            Err(e) => {
                err(&format!("Cannot start: {e}"));
                1
            }
        },
    }
}

pub fn main() -> ! {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            err(&format!("Cannot start: {e}"));
            std::process::exit(1);
        }
    };
    let code = {
        let _entered = rt.enter();
        main_with(&args, Arc::new(Platform::native()))
    };
    // A request handler stuck in a test hook would make dropping the runtime wait forever.
    rt.shutdown_background();
    std::process::exit(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_platform::FakeState;

    fn run(args: &[&str]) -> i32 {
        let dir = tempfile::tempdir().unwrap();
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let platform = Arc::new(Platform::fake(
            FakeState::new(dir.path().join("home")).with_data_dir(dir.path().to_path_buf()),
        ));
        main_with(&args, platform)
    }

    #[test]
    fn version_returns_zero() {
        assert_eq!(run(&["version"]), 0);
    }

    #[test]
    fn help_returns_zero() {
        assert_eq!(run(&["--help"]), 0);
        assert_eq!(run(&[]), 0);
    }

    #[test]
    fn unknown_command_returns_one() {
        assert_eq!(run(&["nope"]), 1);
    }
}
