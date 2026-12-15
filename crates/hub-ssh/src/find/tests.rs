use hub_platform::testing::write_fake_cli;

use super::*;

#[test]
fn the_system_openssh_folder_comes_before_path() {
    let _children = crate::tests::CHILDREN.blocking_read();
    let system = tempfile::tempdir().unwrap();
    let on_path = tempfile::tempdir().unwrap();
    let system_ssh = write_fake_cli(system.path(), "ssh", "OpenSSH").unwrap();
    let path_ssh = write_fake_cli(on_path.path(), "ssh", "OpenSSH").unwrap();
    let path_env = on_path.path().as_os_str();

    assert_eq!(
        find_program("ssh", Some(system.path()), Some(path_env)),
        Some(system_ssh)
    );
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(
        find_program("ssh", Some(empty.path()), Some(path_env)),
        Some(path_ssh.clone())
    );
    assert_eq!(find_program("ssh", None, Some(path_env)), Some(path_ssh));
    assert_eq!(find_program("ssh", Some(empty.path()), None), None);
    assert_eq!(find_program("ssh-keygen", None, Some(path_env)), None);
}

#[test]
fn only_windows_has_a_system_openssh_folder() {
    if cfg!(windows) {
        // The OpenSSH client is an optional Windows feature, on by default.
        if let Some(dir) = hub_platform::system_openssh_dir() {
            assert!(dir.ends_with("System32\\OpenSSH"), "{}", dir.display());
            assert!(dir.is_dir());
        }
    } else {
        assert_eq!(hub_platform::system_openssh_dir(), None);
    }
}
