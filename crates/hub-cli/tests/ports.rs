//! The ports the other test files use (`common::free_port`, `common::free_ports_in_a_row`) are
//! kept from every other test process on this machine by a lock file each.

mod common;

use std::fs::{OpenOptions, TryLockError};

use common::{free_port, free_ports_in_a_row, port_lock_path};

/// A handle of its own is refused the lock, as one in another process would be.
#[track_caller]
fn assert_locked(port: u16) {
    let path = port_lock_path(port);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap_or_else(|e| panic!("cannot open {}: {e}", path.display()));
    let got = file.try_lock();
    assert!(
        matches!(got, Err(TryLockError::WouldBlock)),
        "port {port}: {got:?}"
    );
}

#[test]
fn free_port_holds_a_machine_wide_lock() {
    let first = free_port();
    let second = free_port();
    assert_ne!(first, second);
    assert_locked(first);
    assert_locked(second);
}

#[test]
fn ports_in_a_row_hold_machine_wide_locks() {
    let (first, held) = free_ports_in_a_row(3);
    assert_eq!(held.len(), 3);
    for port in first..first + 3 {
        assert_locked(port);
    }
}
