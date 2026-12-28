use super::*;

const INSTALL: &str = "install it with: cargo install cargo-hakari --locked --version 0.9.39";

/// Lines `cargo tree` printed, with other paths.
const TREE: &str = "\
hub-cli v0.18.0 (F:\\my repo\\crates\\hub-cli) 
hub-platform v0.18.0 (F:\\my repo\\crates\\hub-platform) process
clap_derive v4.6.9 (proc-macro) default
async-trait v0.1.92 (proc-macro) 
itoa v1.0.18 
syn v2.0.119 full,visit
syn v3.0.10 full,visit-mut
";

const LIST: &str = "\
# A comment.
clap_derive default
syn full
syn visit
syn visit-mut  # only macros
";

fn problems(tree: &str, list: &str) -> Vec<String> {
    release_problems(tree, list, &BTreeSet::from(["hub-cli", "hub-platform"]))
}

#[test]
fn hakari_missing_is_skipped_only_off_ci() {
    assert_eq!(
        check_installed(None, false),
        Ok(Installed::Skip(
            "check-hakari: cargo-hakari is not installed, skipped (CI checks it)".to_string()
        ))
    );
    assert_eq!(
        check_installed(None, true),
        Err(format!(
            "check-hakari: cargo-hakari is not installed; {INSTALL}"
        ))
    );
    for ci in [false, true] {
        assert_eq!(
            check_installed(Some("cargo-hakari 0.9.39\n"), ci),
            Ok(Installed::Yes)
        );
        assert_eq!(
            check_installed(Some("cargo-hakari 0.9.38\n"), ci),
            Err(format!(
                "check-hakari: \"cargo-hakari 0.9.38\" found, 0.9.39 needed; {INSTALL}"
            ))
        );
    }
}

#[test]
fn hakari_version_is_the_same_on_ci() {
    let ci = std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml")).unwrap();
    let installed: Vec<_> = ci
        .lines()
        .filter_map(|line| line.trim().strip_prefix("HAKARI_VERSION: "))
        .collect();
    assert_eq!(installed, [HAKARI_VERSION]);
}

#[test]
fn release_features_must_match_the_list() {
    assert_eq!(problems(TREE, LIST), [""; 0]);
    assert_eq!(
        problems(&format!("{TREE}tokio v1.54.1 rt,test-util\n"), LIST),
        [
            "tokio rt: in the release build, not in xtask/release-features.txt",
            "tokio test-util: in the release build, not in xtask/release-features.txt",
        ]
    );
    assert_eq!(
        problems(TREE, &format!("{LIST}syn extra-traits\n")),
        ["syn extra-traits: in xtask/release-features.txt, not in the release build"]
    );
    assert_eq!(
        problems(TREE, &format!("{LIST}syn\n")),
        ["xtask/release-features.txt: not <package> <feature>: syn"]
    );
}

#[test]
fn test_features_never_reach_the_release_tree() {
    let tree = format!(
        "{TREE}hub-platform v0.18.0 (F:\\my repo\\crates\\hub-platform) fake,process\n\
         hub-cli v0.18.0 (F:\\my repo\\crates\\hub-cli) test-hooks,testing\n"
    );
    assert_eq!(
        problems(&tree, LIST),
        [
            "hub-cli test-hooks: a feature for tests is on in the release build",
            "hub-cli testing: a feature for tests is on in the release build",
            "hub-platform fake: a feature for tests is on in the release build",
        ]
    );
}
