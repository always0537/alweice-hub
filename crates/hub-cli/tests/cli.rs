use std::process::Command;

fn exe() -> Command {
    Command::new(env!("CARGO_BIN_EXE_alweice-hub"))
}

#[test]
fn version_prints_name_and_version() {
    let out = exe().arg("--version").output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        concat!("alweice-hub ", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn help_succeeds() {
    let out = exe().arg("--help").output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("Usage: alweice-hub"));
}

#[test]
fn the_client_speaks_the_core_s_api_version() {
    assert_eq!(hub_client::API_VERSION, hub_core::API_VERSION);
}

/// What ssh does with `SSH_ASKPASS`: runs the executable with the prompt as its only argument and
/// reads the password from stdout. Only a prompt for the machine the password is meant for gets
/// it.
#[test]
fn askpass_prints_the_password_from_its_environment() {
    let alias = "alweice-01kfz0abcd";
    let ask = |prompt: &str| {
        exe()
            .arg(prompt)
            .env(hub_ssh::ASKPASS_ENV, "s3cret pass")
            .env(hub_ssh::ASKPASS_HOST_ENV, alias)
            .output()
            .unwrap()
    };
    let out = ask(&format!("keyuser@{alias}'s password: "));
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout), "s3cret pass\n");

    let out = ask(&format!("(keyuser@{alias}) Password: "));
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout), "s3cret pass\n");

    // A jump host's ssh, which inherits the environment, gets nothing.
    let out = ask("jumper@bastion's password: ");
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());

    // Without the machine's alias nothing is answered.
    let out = exe()
        .arg(format!("keyuser@{alias}'s password: "))
        .env(hub_ssh::ASKPASS_ENV, "s3cret pass")
        .env_remove(hub_ssh::ASKPASS_HOST_ENV)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
}

#[test]
fn askpass_without_a_password_fails_quietly() {
    let out = exe()
        .args(["askpass", "Password: "])
        .env_remove(hub_ssh::ASKPASS_ENV)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let help = exe().arg("--help").output().unwrap();
    assert!(!String::from_utf8_lossy(&help.stdout).contains("askpass"));
}

#[test]
fn askpass_by_hand_takes_the_words_after_it() {
    let alias = "alweice-01kfz0abcd";
    let out = exe()
        .args(["askpass", &format!("u@{alias}'s password: ")])
        .env(hub_ssh::ASKPASS_ENV, "by hand")
        .env(hub_ssh::ASKPASS_HOST_ENV, alias)
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout), "by hand\n");
}
