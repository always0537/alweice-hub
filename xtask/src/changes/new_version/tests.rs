use super::*;

const TOML: &str =
    "[workspace.package]\nversion = \"0.9.0\"\n\n[workspace.dependencies]\nzip = \"1\"\n";
const LOCK: &str = "[[package]]\nname = \"hub-core\"\nversion = \"0.9.0\"\n\n[[package]]\nname = \"zip\"\n\
                    version = \"0.9.0\"\nchecksum = \"aa\"\n";

fn changed(path: &str, before: &str, now: &str) -> Changed {
    Changed {
        path: path.to_string(),
        before: before.to_string(),
        now: now.to_string(),
    }
}

fn manifest() -> Changed {
    changed("Cargo.toml", TOML, &TOML.replace("0.9.0", "0.10.0"))
}

fn with(other: Changed) -> bool {
    has_only_new_versions(&[manifest(), other])
}

#[test]
fn a_new_version_is_only_that() {
    assert!(has_only_new_versions(&[manifest()]));
    let now = LOCK.replacen("0.9.0", "0.10.0", 1);
    assert!(with(changed("Cargo.lock", LOCK, &now)));
    let package = "{\n  \"name\": \"web\",\n  \"version\": \"0.9.0\"\n}\n";
    let now = package.replace("0.9.0", "0.10.0");
    assert!(with(changed("web/package.json", package, &now)));
}

#[test]
fn anything_else_is_more_than_a_new_version() {
    let updated = LOCK.replace("0.9.0", "0.10.0").replace("aa", "bb");
    assert!(!with(changed("Cargo.lock", LOCK, &updated)));
    let other_number = LOCK.replacen("0.9.0", "0.11.0", 1);
    assert!(!with(changed("Cargo.lock", LOCK, &other_number)));
    let longer = format!("{LOCK}\n");
    assert!(!with(changed("Cargo.lock", LOCK, &longer)));

    let and_a_dependency = TOML.replace("0.9.0", "0.10.0").replace("\"1\"", "\"2\"");
    let both = changed("Cargo.toml", TOML, &and_a_dependency);
    assert!(!has_only_new_versions(&[both]));
    let only_a_dependency = TOML.replace("\"1\"", "\"2\"");
    let dependency = changed("Cargo.toml", TOML, &only_a_dependency);
    assert!(!has_only_new_versions(&[dependency]));
}

#[test]
fn needs_the_new_version_of_the_workspace() {
    let now = LOCK.replacen("0.9.0", "0.10.0", 1);
    assert!(!has_only_new_versions(&[changed("Cargo.lock", LOCK, &now)]));
    assert!(!has_only_new_versions(&[]));
}

#[test]
fn another_file_is_more_than_a_new_version() {
    let paths = ["Cargo.toml", "crates/hub-core/src/lib.rs"].map(String::from);
    let nowhere = Path::new("no such folder");
    assert_eq!(is_all(nowhere, "HEAD", &paths), Ok(false));
    assert_eq!(is_all(nowhere, "HEAD", &[]), Ok(false));
}
