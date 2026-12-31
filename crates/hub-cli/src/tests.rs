use std::ffi::OsStr;

use super::*;

#[test]
fn the_client_speaks_the_core_s_api_version() {
    assert_eq!(hub_client::API_VERSION, hub_core::API_VERSION);
}

#[test]
fn askpass_is_not_in_the_help() {
    let help = Cli::command().render_long_help().to_string();
    assert!(help.contains("uninstall"), "{help}");
    assert!(!help.contains("askpass"), "{help}");
}

#[test]
fn hub_port_environment_variable_sets_the_port() {
    let cli = Cli::command();
    let serve = cli.find_subcommand("serve").unwrap();
    let port = serve.get_arguments().find(|arg| arg.get_id() == "port");
    assert_eq!(port.unwrap().get_env(), Some(OsStr::new("HUB_PORT")));

    let args = ["alweice-hub", "serve", "--port", "7811"];
    let command = Cli::try_parse_from(args).ok().unwrap().command;
    assert!(matches!(
        command,
        Command::Serve {
            port: Some(7811),
            ..
        }
    ));
}
