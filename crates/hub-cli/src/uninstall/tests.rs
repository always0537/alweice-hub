use super::*;
use hub_platform::FakePlatform;

/// `cleanup` first removes earlier cleanup copies, whether or not its own delete succeeds.
#[test]
fn cleanup_removes_earlier_copies_first() {
    let dir = tempfile::tempdir().unwrap();
    let p = FakePlatform::new(dir.path());
    p.state().alive = Some(Default::default());
    let data = dir.path().join("data");
    std::fs::create_dir_all(data.join("bin")).unwrap();
    let old = data.join("bin").join("alweice-hub.exe.old");
    std::fs::write(&old, "x").unwrap();

    // Held by an install: refused, the copies removed all the same.
    let held = install_lock::acquire(&data).unwrap();
    assert_eq!(cleanup(&p, 1, old.clone()), ExitCode::FAILURE);
    assert_eq!(p.state().cleanup_copies_removed, 1);
    assert!(old.exists());

    drop(held);
    assert_eq!(cleanup(&p, 1, old.clone()), ExitCode::SUCCESS);
    assert_eq!(p.state().cleanup_copies_removed, 2);
    assert!(!old.exists());
}
