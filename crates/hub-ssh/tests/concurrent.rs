//! Calls that change the hub's own files in `<data folder>/ssh`, made at the same time from
//! clones of one `Ssh` (machines added or connected together). No container needed.

#![cfg(feature = "test-hooks")]

use std::path::PathBuf;

use hub_ssh::{Probe, Ssh, parse_target};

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
    // Forgetting at the same time takes out exactly those lines.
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

/// The real `ssh-keygen` (Windows: the system OpenSSH one).
fn keygen() -> PathBuf {
    hub_platform::system_openssh_dir()
        .and_then(|dir| hub_platform::find_executable("ssh-keygen", Some(dir.as_os_str())))
        .or_else(|| {
            hub_platform::find_executable("ssh-keygen", std::env::var_os("PATH").as_deref())
        })
        .expect("ssh-keygen")
}

/// An `ssh` that only says it is OpenSSH 9.6 and succeeds, so `install_key` gets as far as making
/// the key and "running" the remote command; `ssh-keygen` is the real one.
fn ssh_making_keys(data: &std::path::Path, bin: &std::path::Path) -> Ssh {
    let fake =
        hub_platform::testing::write_failing_cli(bin, "ssh", "OpenSSH_9.6p1 fake", 0).unwrap();
    Ssh::new(data.to_path_buf(), PathBuf::from("alweice-hub")).with_ssh_program(fake, keygen())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn first_key_installs_at_the_same_time_make_one_key() {
    let dir = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let ssh = ssh_making_keys(dir.path(), bin.path());
    let os = hub_ssh::RemoteOs::Linux {
        arch: "x86_64".into(),
    };
    let tasks: Vec<_> = (0..6)
        .map(|n| {
            let ssh = ssh.clone();
            let os = os.clone();
            let pinned = hub_ssh::Pinned {
                target: parse_target(&format!("u@10.0.1.{n}")).unwrap(),
                alias: format!("alweice-01keys{n:04}"),
            };
            tokio::spawn(async move {
                ssh.install_key(&pinned, hub_ssh::Secret::new("pw".into()), &os)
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
    // The private key and the public key are one pair.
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
