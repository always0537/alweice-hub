use hub_platform::FakePlatform;

use super::*;

fn set_with(data_dir: &Path, typed: &str) -> Result<(), String> {
    let mut typed = typed.as_bytes();
    let platform = FakePlatform::new(data_dir);
    set_in(data_dir, &platform, |_| read_entry(&mut typed))
}

fn passwords(data_dir: &Path) -> i64 {
    store::open(data_dir)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM auth", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn a_missing_second_entry_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let refused = Err("Passwords don't match.".to_string());
    assert_eq!(set_with(&data, "abcdefgh\n"), refused);
    assert_eq!(passwords(&data), 0);
    assert_eq!(set_with(&data, "abcdefgh\r\nabcdefgh\n"), Ok(()));
    assert_eq!(passwords(&data), 1);
}
