use std::path::PathBuf;

use super::*;

fn strings(args: &[OsString]) -> Vec<String> {
    args.iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

/// The `-o` values, in order.
fn o_values(args: &[OsString]) -> Vec<String> {
    let all = strings(args);
    all.windows(2)
        .filter(|pair| pair[0] == "-o")
        .map(|pair| pair[1].clone())
        .collect()
}

fn has(args: &[OsString], value: &str) -> bool {
    o_values(args).iter().any(|v| v == value)
}

fn has_key(args: &[OsString], key: &str) -> bool {
    o_values(args)
        .iter()
        .any(|v| v.starts_with(&format!("{key}=")))
}

struct Files {
    known_hosts: PathBuf,
    identity: PathBuf,
}

fn files() -> Files {
    Files {
        known_hosts: PathBuf::from("/data/ssh/known_hosts"),
        identity: PathBuf::from("/data/ssh/id_ed25519"),
    }
}

fn fixed<'a>(f: &'a Files, identity: bool) -> Fixed<'a> {
    Fixed {
        config_file: None,
        known_hosts: &f.known_hosts,
        alias: "alweice-01JTEST",
        identity: identity.then_some(f.identity.as_path()),
    }
}

const ALWAYS: &[&str] = &[
    "StrictHostKeyChecking",
    "HostKeyAlias=alweice-01JTEST",
    "ConnectTimeout=10",
    "ForwardAgent=no",
    "ForwardX11=no",
    "ControlMaster=no",
    "ControlPath=none",
    "RemoteCommand=none",
    "RequestTTY=no",
    "PermitLocalCommand=no",
];

fn assert_fixed(args: &[OsString], what: &str) {
    for want in ALWAYS {
        let found = if want.contains('=') {
            has(args, want)
        } else {
            has_key(args, want)
        };
        assert!(found, "{what}: no {want} in {:?}", strings(args));
    }
    assert!(
        has(
            args,
            &format!("UserKnownHostsFile={}", path_value(&files().known_hosts))
        ),
        "{what}: {:?}",
        strings(args)
    );
}

#[test]
fn exec_has_the_fixed_options_and_clears_forwardings() {
    let f = files();
    let args = command(&fixed(&f, true), Purpose::Exec, "dev-box", "sh -c 'id'");
    assert_fixed(&args, "exec");
    assert!(has(&args, "BatchMode=yes"));
    assert!(has(&args, "StrictHostKeyChecking=yes"));
    assert!(has(&args, "ClearAllForwardings=yes"));
    assert!(has(
        &args,
        &format!("IdentityFile={}", path_value(&f.identity))
    ));
    assert!(!strings(&args).contains(&"-L".to_string()));
    let tail = strings(&args[args.len() - 3..]);
    assert_eq!(tail, ["--", "dev-box", "sh -c 'id'"]);
}

#[test]
fn the_identity_file_is_only_there_when_given() {
    let f = files();
    let args = command(&fixed(&f, false), Purpose::Exec, "dev-box", "exit");
    assert!(!has_key(&args, "IdentityFile"), "{:?}", strings(&args));
}

#[test]
fn probe_accepts_a_new_key() {
    let f = files();
    let args = command(&fixed(&f, true), Purpose::Probe, "dev-box", "exit");
    assert_fixed(&args, "probe");
    assert!(has(&args, "StrictHostKeyChecking=accept-new"));
    assert!(has(&args, "HashKnownHosts=no"));
    assert!(!has(&args, "StrictHostKeyChecking=yes"));
    assert!(has(&args, "BatchMode=yes"));
}

#[test]
fn the_password_login_has_no_batch_mode() {
    let f = files();
    let args = command(&fixed(&f, false), Purpose::Password, "dev-box", "exit");
    assert_fixed(&args, "install_key");
    assert!(!has(&args, "BatchMode=yes"));
    assert!(has(&args, "BatchMode=no"));
    assert!(has(
        &args,
        "PreferredAuthentications=password,keyboard-interactive"
    ));
    assert!(has(&args, "NumberOfPasswordPrompts=1"));
    assert!(has(&args, "StrictHostKeyChecking=yes"));
}

#[test]
fn forward_keeps_its_port_and_watches_the_connection() {
    let f = files();
    let purpose = Purpose::Forward {
        local_port: 50123,
        remote_port: 7800,
    };
    let args = command(&fixed(&f, true), purpose, "ssh://u@h:22", "sh -c 'cat'");
    assert_fixed(&args, "forward");
    assert!(!has_key(&args, "ClearAllForwardings"));
    assert!(has(&args, "ExitOnForwardFailure=no"));
    assert!(has(&args, "ServerAliveInterval=4"));
    assert!(has(&args, "ServerAliveCountMax=2"));
    assert!(has(&args, "LogLevel=DEBUG1"));
    assert!(has(&args, "BatchMode=yes"));
    let all = strings(&args);
    let l = all.iter().position(|a| a == "-L").expect("-L");
    assert_eq!(all[l + 1], "127.0.0.1:50123:127.0.0.1:7800");
    assert!(!all.contains(&"-R".to_string()));
}

#[test]
fn a_config_file_is_passed_with_f() {
    let f = files();
    let config = PathBuf::from("/tmp/config");
    let mut fx = fixed(&f, false);
    fx.config_file = Some(&config);
    let args = strings(&command(&fx, Purpose::Exec, "dev-box", "exit"));
    assert_eq!(&args[..2], ["-F", "/tmp/config"]);
}

#[test]
fn paths_are_quoted_for_ssh() {
    assert_eq!(
        path_value(Path::new(r"C:\Users\A B\.alweice-hub\ssh\known_hosts")),
        r#""C:\\Users\\A B\\.alweice-hub\\ssh\\known_hosts""#
    );
    assert_eq!(
        path_value(Path::new("/home/a/100%/x\"y")),
        r#""/home/a/100%%/x\"y""#
    );
}
