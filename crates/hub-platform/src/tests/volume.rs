use std::fs;

use crate::volume_of;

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
