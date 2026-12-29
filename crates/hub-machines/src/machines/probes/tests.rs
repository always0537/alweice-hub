use std::sync::Arc;

use hub_base::clock::ManualClock;
use hub_ssh::{Probe, parse_target};

use super::*;

const START: i64 = 1_800_000_000;

fn probed(machine: Option<&str>) -> Probed {
    let target = parse_target("wc@dev-box:2222").unwrap();
    Probed::new(
        Probe {
            target: target.clone(),
            alias: "alweice-01jf".into(),
            key_type: "ssh-ed25519".into(),
            fingerprint: "SHA256:abc".into(),
            host_key_line: "alweice-01jf ssh-ed25519 AAAA".into(),
            key_works: true,
        },
        target,
        Some(Resolved {
            host: "10.0.0.5".into(),
            port: 2222,
            user: "wc".into(),
        }),
        machine.map(str::to_string),
    )
}

fn probes() -> (Arc<ManualClock>, Probes) {
    let clock = Arc::new(ManualClock::new(START));
    (clock.clone(), Probes::new(clock))
}

#[test]
fn a_probe_is_taken_once() {
    let (_, probes) = probes();
    let id = probes.put(probed(Some("m")));
    assert!(ulid::Ulid::from_string(&id).is_ok(), "{id}");
    let taken = probes.take(&id).unwrap();
    assert_eq!(taken.machine.as_deref(), Some("m"));
    assert_eq!(taken.probe.fingerprint, "SHA256:abc");
    assert_eq!(taken.resolved.unwrap().port, 2222);
    assert!(probes.take(&id).is_none());
    assert!(probes.take("nope").is_none());
}

#[test]
fn each_probe_has_its_own_id() {
    let (_, probes) = probes();
    let a = probes.put(probed(Some("a")));
    let b = probes.put(probed(None));
    assert_ne!(a, b);
    assert_eq!(probes.take(&b).unwrap().machine, None);
    assert_eq!(probes.take(&a).unwrap().machine.as_deref(), Some("a"));
}

#[test]
fn a_probe_expires_after_ten_minutes() {
    let (clock, probes) = probes();
    let kept = probes.put(probed(None));
    let gone = probes.put(probed(None));
    clock.advance(PROBE_TTL_SECS);
    assert!(probes.take(&kept).is_some(), "10 minutes is still in time");
    clock.advance(1);
    assert!(probes.take(&gone).is_none());
}

#[test]
fn a_probe_put_back_keeps_its_age() {
    let (clock, probes) = probes();
    let id = probes.put(probed(None));
    clock.advance(PROBE_TTL_SECS - 1);
    let taken = probes.take(&id).unwrap();
    probes.put_back(id.clone(), taken);
    let taken = probes.take(&id).unwrap();
    probes.put_back(id.clone(), taken);
    clock.advance(2);
    assert!(probes.take(&id).is_none());
}

#[test]
fn putting_a_probe_drops_the_expired_ones() {
    let (clock, probes) = probes();
    let old = probes.put(probed(None));
    clock.advance(PROBE_TTL_SECS + 1);
    probes.put(probed(None));
    assert_eq!(probes.entries().len(), 1);
    assert!(!probes.entries().contains_key(&old));
}
