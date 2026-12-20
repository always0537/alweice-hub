//! `volume_of` on a real file system: a folder and what is in it are on one drive, whose root is
//! above them.

use std::fs;

use hub_platform::volume_of;

#[test]
fn a_folder_and_its_child_share_a_volume_whose_root_is_above_them() {
    let dir = tempfile::tempdir().unwrap();
    let child = dir.path().join("child");
    fs::create_dir(&child).unwrap();
    let top = volume_of(dir.path()).unwrap();
    let inner = volume_of(&child).unwrap();
    assert_eq!(top, inner);
    assert!(!top.id.is_empty());
    let resolved = fs::canonicalize(&child).unwrap();
    let resolved = resolved.to_string_lossy();
    let resolved = resolved.strip_prefix(r"\\?\").unwrap_or(&resolved);
    let resolved = std::path::Path::new(resolved);
    assert!(
        resolved.starts_with(&top.root),
        "{} is not under {}",
        resolved.display(),
        top.root.display()
    );
}

#[test]
fn a_missing_path_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    assert!(volume_of(&dir.path().join("missing")).is_err());
}

#[cfg(windows)]
#[test]
fn windows_roots_start_with_a_drive_letter() {
    let dir = tempfile::tempdir().unwrap();
    let volume = volume_of(dir.path()).unwrap();
    let root = volume.root.to_string_lossy();
    assert!(!root.starts_with(r"\\?\"), "{root}");
    let mut chars = root.chars();
    assert!(
        chars.next().is_some_and(|c| c.is_ascii_alphabetic()),
        "{root}"
    );
    assert_eq!(chars.next(), Some(':'), "{root}");
    assert_eq!(volume.id, root.to_lowercase());
}

#[cfg(unix)]
#[test]
fn linux_root_of_the_file_system_is_slash_or_a_mount_point() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    let volume = volume_of(dir.path()).unwrap();
    let dev = fs::metadata(dir.path()).unwrap().dev();
    assert_eq!(volume.id, dev.to_string());
    assert_eq!(fs::metadata(&volume.root).unwrap().dev(), dev);
    if let Some(parent) = volume.root.parent() {
        assert_ne!(fs::metadata(parent).unwrap().dev(), dev);
    }
}
