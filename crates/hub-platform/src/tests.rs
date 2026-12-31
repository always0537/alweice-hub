use std::env::consts::OS;
use std::fs;

mod process;
mod rename_no_replace;
mod volume;

#[test]
fn the_release_builds_the_assets_this_os_asks_for() {
    let workflow = include_str!("../../../.github/workflows/release.yml");
    let values = |key: &str| -> Vec<&str> {
        let lines = workflow.lines().map(str::trim);
        lines.filter_map(|line| line.strip_prefix(key)).collect()
    };
    let (targets, assets) = (values("target: "), values("asset: "));
    assert_eq!(targets.len(), assets.len());
    let mut of_this_os = 0;
    for (target, asset) in targets.iter().zip(assets) {
        if target.contains(OS) {
            let arch = target.split('-').next().unwrap();
            assert_eq!(super::os::release_asset_name(arch), Some(asset));
            of_this_os += 1;
        }
    }
    assert!(of_this_os > 0, "{targets:?}");
}

#[test]
fn a_file_is_made_with_a_mode() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    let mut made = crate::create_new_with_mode(&file, 0o600).unwrap();
    let want = cfg!(unix).then_some(0o600);
    assert_eq!(crate::unix_mode(&made.metadata().unwrap()), want);
    made.write_all(b"new").unwrap();
    drop(made);
    assert_eq!(fs::read(&file).unwrap(), b"new");

    let again = crate::create_new_with_mode(&file, 0o600).unwrap_err();
    assert_eq!(again.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&file).unwrap(), b"new");
}

#[cfg(feature = "process")]
#[tokio::test]
async fn missing_program_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let cmd = tokio::process::Command::new(dir.path().join("no-such-program"));
    let err = crate::spawn_grouped(cmd)
        .err()
        .expect("spawning a missing program fails");
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound, "{err}");
}
