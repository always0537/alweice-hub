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
