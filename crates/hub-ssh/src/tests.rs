use std::path::PathBuf;
use std::time::Instant;

use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use tokio::sync::RwLock;

use super::*;

/// On Linux a child holds copies of all open descriptors until it runs its program: a port that
/// `free_port` let go can still be listening there (`AddrInUse`).
pub(crate) static CHILDREN: RwLock<()> = RwLock::const_new(());

#[test]
fn ssh_g_output_is_read() {
    let text = "user keyuser\nhostname 127.0.0.1\nport 2222\nidentityfile ~/.ssh/id_rsa\n";
    assert_eq!(
        parse_resolved(text),
        Some(Resolved {
            host: "127.0.0.1".into(),
            port: 2222,
            user: "keyuser".into(),
        })
    );
    assert_eq!(parse_resolved("hostname x\nport 22\n"), None);
}

fn missing_ssh(dir: &std::path::Path) -> Ssh {
    Ssh::new(dir.to_path_buf(), PathBuf::from("alweice-hub"))
        .with_ssh_program(dir.join("no-ssh"), dir.join("no-ssh-keygen"))
}

#[tokio::test]
async fn without_ssh_every_call_is_ssh_missing() {
    let _children = CHILDREN.read().await;
    let dir = tempfile::tempdir().unwrap();
    let ssh = missing_ssh(dir.path());
    let target = parse_target("dev-box").unwrap();
    assert_eq!(ssh.resolve(&target).await, Err(SshError::SshMissing));
    assert_eq!(ssh.probe(&target).await, Err(SshError::SshMissing));
    let pinned = Pinned {
        target,
        alias: "alweice-01TEST".into(),
    };
    let cmd = RemoteCmd::sh("true");
    assert_eq!(
        ssh.exec(&pinned, &cmd, DEFAULT_TIMEOUT).await,
        Err(SshError::SshMissing)
    );
    assert_eq!(ssh.detect_os(&pinned).await, Err(SshError::SshMissing));
    assert_eq!(
        ssh.forward(&pinned, 7800, &cmd).await.unwrap_err(),
        SshError::SshMissing
    );
    let linux = RemoteOs::Linux {
        arch: "x86_64".into(),
    };
    let password = Secret::new("pw".into());
    assert_eq!(
        ssh.detect_os_with_password(&pinned, &password).await,
        Err(SshError::SshMissing)
    );
    assert_eq!(
        ssh.install_key(&pinned, password, &linux).await,
        Err(SshError::SshMissing)
    );
}

#[test]
fn config_hosts_reads_the_given_config_file() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    std::fs::write(&config, "Host one two\nHost *\n").unwrap();
    let ssh =
        Ssh::new(dir.path().to_path_buf(), PathBuf::from("alweice-hub")).with_config_file(config);
    assert_eq!(ssh.config_hosts(), ["one", "two"]);
}

#[test]
fn the_detect_line_is_sent_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let ssh = Ssh::new(dir.path().to_path_buf(), PathBuf::from("alweice-hub"));
    let pinned = Pinned {
        target: parse_target("u@h:2222").unwrap(),
        alias: "alweice-01TEST".into(),
    };
    let args = ssh.args(
        &ssh.known_hosts(),
        &pinned.alias,
        Purpose::Exec,
        &pinned.target.destination(),
        &RemoteCmd::detect().to_ssh_arg(),
    );
    let last: Vec<String> = args[args.len() - 3..]
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        last,
        ["--", "ssh://u@h:2222", "echo hub-detect %OS% $PSHOME"]
    );
}

#[test]
fn the_hubs_key_is_offered_once_it_exists() {
    let dir = tempfile::tempdir().unwrap();
    let ssh = Ssh::new(dir.path().to_path_buf(), PathBuf::from("alweice-hub"));
    let offered = |ssh: &Ssh| {
        ssh.args(&ssh.known_hosts(), "a", Purpose::Exec, "h", "exit")
            .iter()
            .any(|a| a.to_string_lossy().starts_with("IdentityFile="))
    };
    assert!(!offered(&ssh));
    std::fs::create_dir_all(dir.path().join("ssh")).unwrap();
    std::fs::write(dir.path().join("ssh").join("id_ed25519"), "key").unwrap();
    assert!(offered(&ssh));
}

#[tokio::test]
async fn pin_and_forget_report_io_errors_of_the_hubs_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("ssh"), "x").unwrap();
    let ssh = Ssh::new(dir.path().to_path_buf(), PathBuf::from("alweice-hub"));
    let probe = Probe {
        target: parse_target("h").unwrap(),
        alias: "alweice-01TEST".into(),
        key_type: "ssh-ed25519".into(),
        fingerprint: "SHA256:x".into(),
        host_key_line: "alweice-01TEST ssh-ed25519 AAAA".into(),
        key_works: true,
    };
    assert!(matches!(ssh.pin(&probe).await, Err(SshError::Io(_))));
    assert!(matches!(
        ssh.forget_host_key("alweice-01TEST").await,
        Err(SshError::Io(_))
    ));
    assert!(matches!(
        ssh.probe(&probe.target).await,
        Err(SshError::Io(_))
    ));
}

fn fake_ssh(dir: &std::path::Path, version: &str) -> Ssh {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let ssh = hub_platform::testing::write_failing_cli(&bin, "ssh", version, 0).unwrap();
    Ssh::new(dir.to_path_buf(), PathBuf::from("alweice-hub"))
        .with_ssh_program(ssh, bin.join("no-ssh-keygen"))
}

#[tokio::test]
async fn install_key_needs_openssh_8_4() {
    let _children = CHILDREN.read().await;
    let dir = tempfile::tempdir().unwrap();
    let ssh = fake_ssh(dir.path(), "OpenSSH_for_Windows_8.1p1, LibreSSL 3.0.2");
    let pinned = Pinned {
        target: parse_target("h").unwrap(),
        alias: "alweice-01test".into(),
    };
    let linux = RemoteOs::Linux {
        arch: "x86_64".into(),
    };
    assert_eq!(
        ssh.install_key(&pinned, Secret::new("pw".into()), &linux)
            .await,
        Err(SshError::SshMissing)
    );
}

#[tokio::test]
async fn install_key_reports_io_errors_of_the_hubs_key() {
    let _children = CHILDREN.read().await;
    let dir = tempfile::tempdir().unwrap();
    let ssh = fake_ssh(dir.path(), "OpenSSH_9.6p1 Ubuntu-3ubuntu13.20");
    std::fs::write(dir.path().join("ssh"), "x").unwrap();
    let pinned = Pinned {
        target: parse_target("h").unwrap(),
        alias: "alweice-01test".into(),
    };
    let linux = RemoteOs::Linux {
        arch: "x86_64".into(),
    };
    assert!(matches!(
        ssh.install_key(&pinned, Secret::new("pw".into()), &linux)
            .await,
        Err(SshError::Io(_))
    ));
}

#[test]
fn askpass_answers_only_the_prompts_for_the_machine() {
    let alias = "alweice-01kfz0abcd";
    assert!(askpass_reply(
        &format!("pwuser@{alias}'s password: "),
        alias
    ));
    assert!(askpass_reply(
        &format!("(pwuser@{alias}) Password: "),
        alias
    ));
    assert!(!askpass_reply("jumper@bastion's password: ", alias));
    assert!(!askpass_reply("(jumper@bastion) Password: ", alias));
    assert!(!askpass_reply(
        &format!("Enter passphrase for key '/home/u/.ssh/{alias}': "),
        alias
    ));
    assert!(!askpass_reply("pwuser@'s password: ", ""));
}

#[tokio::test]
async fn the_hubs_key_is_made_once_and_private() {
    let _children = CHILDREN.read().await;
    let dir = tempfile::tempdir().unwrap();
    let ssh = Ssh::new(dir.path().to_path_buf(), PathBuf::from("alweice-hub"));
    let public = ssh.ensure_key().await.unwrap();
    assert!(public.starts_with("ssh-ed25519 "), "{public}");
    let private = dir.path().join("ssh").join("id_ed25519");
    assert_eq!(
        hub_platform::testing::private_file_problem(&private).unwrap(),
        None
    );
    assert_eq!(ssh.ensure_key().await.unwrap(), public);
}

#[tokio::test]
async fn a_busy_local_port_is_replaced_twice_at_most() {
    let _children = CHILDREN.read().await;
    let dir = tempfile::tempdir().unwrap();
    let busy = "channel_setup_fwd_listener_tcpip: cannot listen to port: 5000";
    let ssh = fake_ssh(dir.path(), busy);
    let pinned = Pinned {
        target: parse_target("h").unwrap(),
        alias: "alweice-01test".into(),
    };
    let cmd = RemoteCmd::sh("true");
    let all_busy = ssh.clone().with_forward_ports(vec![5000, 5000, 5000]);
    assert_eq!(
        all_busy.forward(&pinned, 7800, &cmd).await.unwrap_err(),
        SshError::ForwardFailed
    );
    let last_free = ssh.with_forward_ports(vec![5000, 5000, 5001]);
    let err = last_free.forward(&pinned, 7800, &cmd).await.unwrap_err();
    assert!(matches!(err, SshError::Remote { code: 0, .. }), "{err:?}");
}

fn probe(n: usize) -> Probe {
    let alias = format!("alweice-01concurrent{n:04}");
    Probe {
        target: parse_target(&format!("u@10.0.0.{n}")).unwrap(),
        host_key_line: format!("{alias} ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAKEY{n:04}"),
        alias,
        key_type: "ssh-ed25519".into(),
        fingerprint: format!("SHA256:{n}"),
        key_works: true,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pins_at_the_same_time_keep_every_line() {
    let dir = tempfile::tempdir().unwrap();
    let ssh = Ssh::new(dir.path().to_path_buf(), PathBuf::from("alweice-hub"));
    for round in 0..5 {
        let probes: Vec<Probe> = (0..8).map(|n| probe(round * 8 + n)).collect();
        let tasks: Vec<_> = probes
            .iter()
            .cloned()
            .map(|p| {
                let ssh = ssh.clone();
                tokio::spawn(async move { ssh.pin(&p).await })
            })
            .collect();
        for task in tasks {
            task.await.unwrap().unwrap();
        }
        let text = std::fs::read_to_string(dir.path().join("ssh").join("known_hosts")).unwrap();
        for p in &probes {
            assert_eq!(
                text.lines().filter(|l| *l == p.host_key_line).count(),
                1,
                "{} missing in round {round}:\n{text}",
                p.alias
            );
        }
    }
    let gone: Vec<String> = (0..20).map(|n| probe(n).alias).collect();
    let tasks: Vec<_> = gone
        .iter()
        .cloned()
        .map(|alias| {
            let ssh = ssh.clone();
            tokio::spawn(async move { ssh.forget_host_key(&alias).await })
        })
        .collect();
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    let text = std::fs::read_to_string(dir.path().join("ssh").join("known_hosts")).unwrap();
    assert_eq!(text.lines().count(), 20, "{text}");
    for n in 20..40 {
        assert!(text.contains(&probe(n).host_key_line));
    }
}

fn keygen() -> PathBuf {
    hub_platform::system_openssh_dir()
        .and_then(|dir| hub_platform::find_executable("ssh-keygen", Some(dir.as_os_str())))
        .or_else(|| {
            hub_platform::find_executable("ssh-keygen", std::env::var_os("PATH").as_deref())
        })
        .expect("ssh-keygen")
}

fn ssh_making_keys(data: &std::path::Path, bin: &std::path::Path) -> Ssh {
    let fake =
        hub_platform::testing::write_failing_cli(bin, "ssh", "OpenSSH_9.6p1 fake", 0).unwrap();
    Ssh::new(data.to_path_buf(), PathBuf::from("alweice-hub")).with_ssh_program(fake, keygen())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn first_key_installs_at_the_same_time_make_one_key() {
    let _children = CHILDREN.read().await;
    let dir = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let ssh = ssh_making_keys(dir.path(), bin.path());
    let os = RemoteOs::Linux {
        arch: "x86_64".into(),
    };
    let tasks: Vec<_> = (0..6)
        .map(|n| {
            let ssh = ssh.clone();
            let os = os.clone();
            let pinned = Pinned {
                target: parse_target(&format!("u@10.0.1.{n}")).unwrap(),
                alias: format!("alweice-01keys{n:04}"),
            };
            tokio::spawn(async move {
                ssh.install_key(&pinned, Secret::new("pw".into()), &os)
                    .await
            })
        })
        .collect();
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    let ssh_dir = dir.path().join("ssh");
    let mut names: Vec<String> = std::fs::read_dir(&ssh_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["id_ed25519", "id_ed25519.pub"]);
    let keygen_out = std::process::Command::new(keygen())
        .arg("-y")
        .arg("-f")
        .arg(ssh_dir.join("id_ed25519"))
        .output()
        .unwrap();
    assert!(keygen_out.status.success());
    let derived = String::from_utf8_lossy(&keygen_out.stdout);
    let public = std::fs::read_to_string(ssh_dir.join("id_ed25519.pub")).unwrap();
    let key_of = |line: &str| {
        line.split_whitespace()
            .take(2)
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(key_of(&derived), key_of(&public));
}

#[tokio::test]
async fn a_command_that_runs_too_long_is_ended() {
    let _children = CHILDREN.read().await;
    let dir = tempfile::tempdir().unwrap();
    let slow = CliScript {
        grandchild: true,
        stay_after_eof: true,
        ..CliScript::default()
    };
    let program = write_recording_cli(dir.path(), "ssh", &slow).unwrap();
    let ssh = Ssh::new(dir.path().to_path_buf(), PathBuf::from("alweice-hub"))
        .with_ssh_program(program.clone(), dir.path().join("no-ssh-keygen"));
    let pinned = Pinned {
        target: parse_target("h").unwrap(),
        alias: "alweice-01test".into(),
    };
    let cmd = RemoteCmd::sh("sleep 60");
    // While a blocking task runs, Tokio does not move a paused clock on its own.
    tokio::time::pause();
    let started = tokio::task::spawn_blocking(move || pids_of(&program));
    let (done, (pids, resumed)) =
        tokio::join!(ssh.exec(&pinned, &cmd, Duration::from_millis(100)), async {
            let pids = started.await.unwrap();
            tokio::time::resume();
            (pids, Instant::now())
        });
    assert_eq!(done, Err(SshError::Timeout));
    assert!(resumed.elapsed() < Duration::from_secs(10));
    let gone = || !pids.iter().any(|&pid| hub_platform::native().is_alive(pid));
    until("both processes end", gone);
}

fn pids_of(program: &std::path::Path) -> [u32; 2] {
    let mut pids = None;
    until("both processes start", || {
        pids = read_recording(program)
            .ok()
            .and_then(|r| Some([r.pid, r.grandchild_pid?]));
        pids.is_some()
    });
    pids.unwrap()
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "not in time: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
