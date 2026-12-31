use clap::Parser;
use hub_platform::FakePlatform;

use super::*;
use crate::{Cli, Command};

#[test]
fn data_dir_option_wins_over_hub_data_dir() {
    let here = std::env::current_dir().unwrap();
    let (option, variable) = (here.join("opt"), here.join("env"));
    let args = [
        "alweice-hub".as_ref(),
        "serve".as_ref(),
        "--data-dir".as_ref(),
        option.as_os_str(),
    ];
    let command = Cli::try_parse_from(args).ok().unwrap().command;
    let Command::Serve {
        data_dir: given, ..
    } = command
    else {
        panic!("not serve");
    };
    let p = FakePlatform::new(&here);
    let variable = Some(variable.into_os_string());
    let dir = |given, variable| data_dir_from(&p, given, variable).unwrap();
    assert_eq!(dir(given, variable.clone()), option);
    assert_eq!(dir(None, variable), here.join("env"));
}

#[test]
fn a_folder_named_from_here_is_made_absolute() {
    let here = std::env::current_dir().unwrap();
    let p = FakePlatform::new(&here);
    let named = |given: Option<&str>, variable: Option<&str>| {
        data_dir_from(&p, given.map(PathBuf::from), variable.map(OsString::from)).unwrap()
    };
    assert_eq!(named(None, Some("data")), here.join("data"));
    assert_eq!(named(Some("data"), None), here.join("data"));
}
