use std::fs;

use super::smoke::{has_console_policy, host_and_path, version_matches};
use super::*;

/// A repo root holding only the two version files, at `version`.
fn root_at(version: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("web")).unwrap();
    fs::write(
        dir.path().join("Cargo.toml"),
        format!("[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"{version}\"\n"),
    )
    .unwrap();
    fs::write(
        dir.path().join("web").join("package.json"),
        format!("{{\"name\": \"web\", \"version\": \"{version}\"}}"),
    )
    .unwrap();
    dir
}

#[test]
fn verify_accepts_a_matching_tag() {
    let root = root_at("0.3.1");
    assert_eq!(verify_tag("v0.3.1", root.path()).unwrap(), "0.3.1");
}

#[test]
fn verify_rejects_other_tag_forms() {
    let root = root_at("0.3.1");
    for tag in [
        "v0.3",
        "0.3.1",
        "v0.3.1-rc1",
        "desktop-v0.3.1",
        "v0.3.1.0",
        "V0.3.1",
    ] {
        let err = verify_tag(tag, root.path()).unwrap_err();
        assert!(
            err.contains("is not v<major>.<minor>.<patch>"),
            "{tag}: {err}"
        );
    }
}

#[test]
fn verify_rejects_versions_that_differ() {
    let root = root_at("0.3.1");
    let err = verify_tag("v0.3.2", root.path()).unwrap_err();
    assert!(err.contains("does not match the version 0.3.1"), "{err}");

    let package = root.path().join("web").join("package.json");
    fs::write(&package, "{\"version\": \"0.3.2\"}").unwrap();
    for tag in ["v0.3.1", "v0.3.2"] {
        let err = verify_tag(tag, root.path()).unwrap_err();
        assert!(err.contains("Versions differ"), "{tag}: {err}");
    }
}

#[test]
fn verify_the_repo_itself() {
    let version = version::check_versions(&repo_root()).unwrap();
    assert_eq!(
        verify_tag(&format!("v{version}"), &repo_root()).unwrap(),
        version
    );
}

fn published(tags: &[&str]) -> String {
    let list: Vec<_> = tags
        .iter()
        .map(|t| serde_json::json!({ "tagName": t }))
        .collect();
    serde_json::Value::Array(list).to_string()
}

#[test]
fn latest_only_when_larger_than_every_published_version() {
    assert!(is_latest("0.3.1", &published(&[])).unwrap());
    assert!(is_latest("0.3.1", &published(&["v0.1.0", "v0.3.0"])).unwrap());
    assert!(!is_latest("0.3.1", &published(&["v0.1.0", "v0.4.0"])).unwrap());
    assert!(!is_latest("0.3.1", &published(&["v1.0.0"])).unwrap());
    // Numbers, not text.
    assert!(is_latest("0.10.0", &published(&["v0.9.9"])).unwrap());
    assert!(!is_latest("0.9.9", &published(&["v0.10.0"])).unwrap());
}

#[test]
fn latest_ignores_its_own_tag_and_other_tags() {
    // Its own tag: a re-run after the Release was published.
    assert!(is_latest("0.3.1", &published(&["v0.3.1", "v0.1.0"])).unwrap());
    assert!(
        is_latest(
            "0.3.1",
            &published(&["desktop-v1.0.0", "v9.0.0-rc1", "nightly", "v0.2.0"])
        )
        .unwrap()
    );
    assert!(is_latest("v0.3.1", "[]").is_err());
    assert!(is_latest("0.3.1", "{}").is_err());
}

#[test]
fn sha256sums_leave_out_the_sums_and_its_signature() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("install.sh"), b"b").unwrap();
    fs::write(dir.path().join("SHA256SUMS"), b"old").unwrap();
    fs::write(dir.path().join("SHA256SUMS.sig"), b"old signature").unwrap();
    fs::write(dir.path().join("alweice-web.tar.gz"), b"a").unwrap();
    fs::write(dir.path().join("Zeta"), b"a").unwrap();
    let text = sha256sums(dir.path()).unwrap();
    assert_eq!(
        text,
        "ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb  Zeta\n\
         ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb  alweice-web.tar.gz\n\
         3e23e8160039594a33894f6564e1b1348bbd7a0088d42c4acb73eeaed59c009d  install.sh\n"
    );
    // What install and the scripts read back.
    let sums = hub_client::release::parse_sha256sums(&text).unwrap();
    assert_eq!(sums.len(), 3);
}

#[test]
fn sha256sums_of_an_empty_folder_fail() {
    let dir = tempfile::tempdir().unwrap();
    assert!(sha256sums(dir.path()).is_err());
}

#[test]
fn pages_site_holds_the_two_scripts_and_an_index() {
    let scripts = tempfile::tempdir().unwrap();
    fs::write(scripts.path().join("install.ps1"), "ps1").unwrap();
    fs::write(scripts.path().join("install.sh"), "sh").unwrap();
    fs::write(scripts.path().join("other.txt"), "no").unwrap();
    let out = tempfile::tempdir().unwrap();
    let site = out.path().join("site");
    pages_site(scripts.path(), &site).unwrap();
    let mut names: Vec<_> = fs::read_dir(&site)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["index.html", "install.ps1", "install.sh"]);
    assert_eq!(fs::read_to_string(site.join("install.ps1")).unwrap(), "ps1");
    assert_eq!(fs::read_to_string(site.join("install.sh")).unwrap(), "sh");
    assert!(
        fs::read_to_string(site.join("index.html"))
            .unwrap()
            .contains(README_URL)
    );
    // Not into a folder that already holds something.
    assert!(pages_site(scripts.path(), &site).is_err());
}

#[test]
fn pages_site_needs_both_scripts() {
    let scripts = tempfile::tempdir().unwrap();
    fs::write(scripts.path().join("install.ps1"), "ps1").unwrap();
    let out = tempfile::tempdir().unwrap();
    assert!(pages_site(scripts.path(), &out.path().join("site")).is_err());
}

#[test]
fn smoke_helpers() {
    assert!(version_matches("alweice-hub 0.3.1\n", "0.3.1"));
    assert!(!version_matches("alweice-hub 0.3.10\n", "0.3.1"));
    assert!(!version_matches("", "0.3.1"));
    assert_eq!(
        host_and_path("http://127.0.0.1:9/api/auth/state"),
        Some(("127.0.0.1:9", "/api/auth/state"))
    );
    assert_eq!(host_and_path("https://x/"), None);
    assert!(has_console_policy(
        b"<x consoleAllocationPolicy=\"detached\"/>"
    ));
    assert!(!has_console_policy(b"<x/>"));
}

/// The production base the workflow renders the scripts with is the one the executable has.
#[test]
fn release_yml_uses_the_production_base() {
    let text = fs::read_to_string(
        repo_root()
            .join(".github")
            .join("workflows")
            .join("release.yml"),
    )
    .unwrap();
    assert!(
        text.contains(&format!(
            "--base {}",
            hub_client::release::PRODUCTION_RELEASE_BASE
        )),
        "release.yml must render the scripts with PRODUCTION_RELEASE_BASE"
    );
}
