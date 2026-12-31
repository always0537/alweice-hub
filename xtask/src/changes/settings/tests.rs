use super::*;

const METADATA: &str = r#"{
    "workspace_members": ["files", "core", "cli", "hack"],
    "packages": [
        {"id": "files", "name": "hub-files", "manifest_path": "/repo/crates/hub-files/Cargo.toml",
         "dependencies": [{"name": "zip"}, {"name": "workspace-hack"}]},
        {"id": "core", "name": "hub-core", "manifest_path": "/repo/crates/hub-core/Cargo.toml",
         "dependencies": [{"name": "hub-files"}, {"name": "axum"}, {"name": "workspace-hack"}]},
        {"id": "cli", "name": "hub-cli", "manifest_path": "/repo/crates/hub-cli/Cargo.toml",
         "dependencies": [{"name": "hub-core"}, {"name": "ring", "rename": "crypto"}]},
        {"id": "hack", "name": "workspace-hack",
         "manifest_path": "/repo/crates/workspace-hack/Cargo.toml", "dependencies": []}
    ]
}"#;

const REGISTRY: &str = "registry+https://github.com/rust-lang/crates.io-index";

fn workspace() -> Workspace {
    Workspace::parse(METADATA, "/repo").unwrap()
}

fn crate_with(name: &str, dependencies: &[&str]) -> String {
    format!("[[package]]\nname = {name:?}\nversion = \"0.1.0\"\ndependencies = {dependencies:?}\n")
}

fn external(name: &str, version: &str, dependencies: &[&str]) -> String {
    format!(
        "[[package]]\nname = {name:?}\nversion = {version:?}\nsource = {REGISTRY:?}\n\
         checksum = \"{name}-{version}\"\ndependencies = {dependencies:?}\n"
    )
}

fn lock() -> Vec<String> {
    vec![
        crate_with("hub-files", &["zip", "workspace-hack"]),
        crate_with("hub-core", &["hub-files", "axum", "workspace-hack"]),
        crate_with("hub-cli", &["hub-core"]),
        crate_with("workspace-hack", &["serde"]),
        external("zip", "1.0.0", &["crc"]),
        external("crc", "1.0.0", &[]),
        external("axum", "1.0.0", &[]),
        external("serde", "1.0.0", &[]),
    ]
}

fn lock_with(changes: &[(usize, String)]) -> Vec<String> {
    let mut lock = lock();
    for (index, package) in changes {
        lock[*index] = package.clone();
    }
    lock
}

fn compare_locks(before: &[String], now: &[String]) -> ChangedCrates {
    crates_of_changed_lock(&before.concat(), &now.concat(), &workspace())
}

fn crates(names: &[&str]) -> ChangedCrates {
    Ok(names.iter().map(|name| name.to_string()).collect())
}

#[test]
fn a_changed_section_of_a_crate_is_that_crate() {
    let now = lock_with(&[(2, crate_with("hub-cli", &["hub-core", "hub-files"]))]);
    assert_eq!(compare_locks(&lock(), &now), crates(&["hub-cli"]));
    assert_eq!(compare_locks(&lock(), &lock()), crates(&[]));
}

#[test]
fn a_new_or_updated_package_is_the_nearest_crates_that_use_it() {
    let updated = lock_with(&[(5, external("crc", "1.0.1", &[]))]);
    assert_eq!(compare_locks(&lock(), &updated), crates(&["hub-files"]));

    let mut added = lock_with(&[(4, external("zip", "1.0.0", &["crc", "simd"]))]);
    added.push(external("simd", "1.0.0", &[]));
    assert_eq!(compare_locks(&lock(), &added), crates(&["hub-files"]));

    let republished = external("axum", "1.0.0", &[]).replace("axum-1.0.0", "other");
    assert_eq!(
        compare_locks(&lock(), &lock_with(&[(6, republished)])),
        crates(&["hub-core"])
    );
}

#[test]
fn a_removed_package_is_the_crates_that_used_it() {
    let mut now = lock_with(&[(4, external("zip", "1.0.0", &[]))]);
    now.remove(5);
    assert_eq!(compare_locks(&lock(), &now), crates(&["hub-files"]));

    let before = Lock::parse(&lock().concat()).unwrap();
    let now = Lock::parse(&now.concat()).unwrap();
    let names = BTreeSet::from(["hub-files", "hub-core"]);
    assert_eq!(
        Ok(before.nearest_crates_using(before.gone_in(&now), &names)),
        crates(&["hub-files"])
    );
}

#[test]
fn a_package_of_the_workspace_hack_reaches_it() {
    let now = lock_with(&[(7, external("serde", "1.0.1", &[]))]);
    assert_eq!(compare_locks(&lock(), &now), crates(&["workspace-hack"]));
    let now = lock_with(&[(3, crate_with("workspace-hack", &["serde", "crc"]))]);
    assert_eq!(compare_locks(&lock(), &now), crates(&["workspace-hack"]));
}

#[test]
fn a_second_version_changes_only_the_crate_that_uses_it() {
    let mut now = lock_with(&[
        (2, crate_with("hub-cli", &["hub-core", "serde 2.0.0"])),
        (3, crate_with("workspace-hack", &["serde 1.0.0"])),
    ]);
    now.push(external("serde", "2.0.0", &[]));
    assert_eq!(compare_locks(&lock(), &now), crates(&["hub-cli"]));
}

#[test]
fn names_a_package_in_each_way_of_the_lock_file() {
    let id = |source: &str| PackageId {
        name: "vte".to_string(),
        version: "0.15.0".to_string(),
        source: Some(source.to_string()),
    };
    let registry = id(REGISTRY);
    for dependency in ["vte", "vte 0.15.0", &format!("vte 0.15.0 ({REGISTRY})")] {
        assert!(registry.is_named_by(dependency), "{dependency}");
    }
    for dependency in ["vt", "vte 0.14.0", "vte 0.15.0 (git+https://a/vte)"] {
        assert!(!registry.is_named_by(dependency), "{dependency}");
    }
    let git = id("git+https://a/vte?rev=1#123456");
    assert!(git.is_named_by("vte 0.15.0 (git+https://a/vte?rev=1)"));
    assert!(!git.is_named_by("vte 0.15.0 (git+https://a/vte)"));
}

#[test]
fn a_lock_that_cannot_be_read_says_why() {
    for (now, why) in [
        ("version = 4", "cannot read: no list of packages"),
        (
            "[[package]]\nname = 'a'",
            "cannot read: a package has no version",
        ),
        (
            "[[package]]\nname = 'a'\nversion = '1'\ndependencies = ['b']",
            "cannot read: \"b\" does not name one package",
        ),
    ] {
        let error = Err(why.to_string());
        assert_eq!(
            crates_of_changed_lock(&lock().concat(), now, &workspace()),
            error
        );
        assert_eq!(
            crates_of_changed_lock(now, &lock().concat(), &workspace()),
            error
        );
    }
    let not_toml = crates_of_changed_lock("<<<<<<< HEAD", &lock().concat(), &workspace());
    assert!(not_toml.unwrap_err().starts_with("cannot read: "));
}

const MANIFEST: &str = r#"
[workspace]
members = ["crates/hub-core", "crates/hub-files"]
[workspace.package]
version = "0.1.0"
[workspace.dependencies]
axum = "1"
crypto = { version = "1", package = "ring" }
zip = "1"
[profile.dev.package.argon2]
opt-level = 3
"#;

fn compare_manifests(from: &str, to: &str) -> ChangedCrates {
    assert!(MANIFEST.contains(from), "{from}");
    crates_of_changed_manifest(MANIFEST, &MANIFEST.replacen(from, to, 1), &workspace())
}

#[test]
fn a_shared_dependency_is_the_crates_that_declare_it() {
    for (from, to, expected) in [
        ("zip = \"1\"", "zip = \"2\"", &["hub-files"][..]),
        (
            "version = \"1\", package",
            "version = \"2\", package",
            &["hub-cli"],
        ),
        (
            "axum = \"1\"",
            "axum = \"2\"\nhub-files = \"1\"",
            &["hub-core"],
        ),
        ("zip = \"1\"", "zip = \"1\"\nunused = \"1\"", &[]),
        (
            "[workspace.dependencies]",
            "# why\n[workspace.dependencies]",
            &[],
        ),
    ] {
        assert_eq!(compare_manifests(from, to), crates(expected), "{to}");
    }
}

#[test]
fn members_may_only_be_added() {
    let files = "\"crates/hub-files\"";
    assert_eq!(
        compare_manifests(files, "\"crates/hub-new\", \"crates/hub-files\""),
        crates(&[])
    );
    assert_eq!(
        compare_manifests(files, "\"crates/hub-new\""),
        Err("workspace.members".to_string())
    );
}

#[test]
fn any_other_section_is_everything() {
    for (from, to, section) in [
        ("\"0.1.0\"", "\"0.2.0\"", "workspace.package"),
        ("opt-level = 3", "opt-level = 2", "profile"),
        (
            "[profile",
            "[workspace.lints.rust]\nx = 'deny'\n[profile",
            "workspace.lints",
        ),
        (
            "[profile",
            "[patch.crates-io]\nzip = { path = 'zip' }\n[profile",
            "patch",
        ),
        (
            "[workspace]",
            "[workspace]\nresolver = '2'",
            "workspace.resolver",
        ),
    ] {
        assert_eq!(compare_manifests(from, to), Err(section.to_string()));
    }
    let not_toml = crates_of_changed_manifest(MANIFEST, "[workspace", &workspace());
    assert!(not_toml.unwrap_err().starts_with("cannot read: "));
}

#[test]
fn reads_only_the_changed_settings() {
    let folder = tempfile::tempdir().unwrap();
    let read = |changed: &[&str]| {
        let changed: Vec<String> = changed.iter().map(|path| path.to_string()).collect();
        super::read(folder.path(), "HEAD^1", &changed, &workspace())
    };
    assert_eq!(
        read(&["docs/proxy.md", "web/Cargo.toml"]),
        ChangedSettings::new()
    );
    let outside_git = read(&["Cargo.lock"]);
    let why = outside_git["Cargo.lock"].as_ref().unwrap_err();
    assert!(why.starts_with("cannot read: git show failed: "), "{why}");
}
