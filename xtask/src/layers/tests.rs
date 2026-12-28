use serde_json::json;

use super::*;

/// Its name, and its dependencies as (name, kind).
type Crate<'a> = (&'a str, &'a [(&'a str, Option<&'a str>)]);

/// What cargo prints for a workspace of these crates;
/// the dependencies named `hub-*` are in the workspace, the others from a registry.
fn metadata(crates: &[Crate]) -> String {
    let id = |name: &str| format!("path+file:///repo/crates/{name}#1.0.0");
    let packages: Vec<_> = crates
        .iter()
        .map(|(name, dependencies)| {
            let dependencies: Vec<_> = dependencies
                .iter()
                .map(|(name, kind)| {
                    let path = name
                        .starts_with("hub-")
                        .then(|| format!("/repo/crates/{name}"));
                    json!({"name": name, "kind": kind, "path": path})
                })
                .collect();
            json!({"id": id(name), "name": name, "dependencies": dependencies})
        })
        .collect();
    let members: Vec<_> = crates.iter().map(|(name, _)| id(name)).collect();
    json!({"packages": packages, "workspace_members": members}).to_string()
}

fn problems(crates: &[Crate]) -> Vec<String> {
    check(&metadata(crates)).unwrap()
}

const NONE: Vec<String> = Vec::new();

#[test]
fn edges_outside_the_table_fail() {
    let found = problems(&[
        ("hub-base", &[]),
        ("hub-machines", &[("hub-base", None)]),
        ("hub-files", &[("hub-base", None), ("hub-machines", None)]),
        ("hub-folders", &[("hub-files", Some("build"))]),
        // Allowed for a dev-dependency only.
        ("hub-plugins", &[("hub-agents", None)]),
        ("hub-agents", &[]),
    ]);
    assert_eq!(
        found,
        [
            "hub-files → hub-machines (normal) is not allowed",
            "hub-folders → hub-files (build) is not allowed",
            "hub-plugins → hub-agents (normal) is not allowed",
        ]
    );
}

#[test]
fn allowed_dev_edges_pass() {
    let found = problems(&[
        ("hub-base", &[]),
        ("hub-agents", &[]),
        (
            "hub-plugins",
            &[
                ("hub-base", None),
                ("hub-agents", Some("dev")),
                // Again, to turn its `testing` feature on.
                ("hub-base", Some("dev")),
            ],
        ),
        (
            "hub-core",
            &[("hub-plugins", None), ("hub-base", Some("dev"))],
        ),
    ]);
    assert_eq!(found, NONE);
}

#[test]
fn dev_edges_outside_the_table_fail() {
    let found = problems(&[
        ("hub-files", &[("hub-sessions", Some("dev"))]),
        ("hub-sessions", &[]),
    ]);
    assert_eq!(found, ["hub-files → hub-sessions (dev) is not allowed"]);
}

#[test]
fn missing_crates_are_skipped() {
    // Only two of the table's crates exist.
    let found = problems(&[("hub-base", &[]), ("hub-core", &[("hub-base", None)])]);
    assert_eq!(found, NONE);
}

#[test]
fn lower_crates_are_not_checked() {
    let found = problems(&[
        ("hub-platform", &[]),
        (
            "hub-files",
            &[
                ("hub-platform", None),
                ("hub-client", Some("dev")),
                ("tokio", None),
            ],
        ),
        // Not in the table itself, so it may use any crate.
        ("hub-cli", &[("hub-core", None)]),
        ("hub-core", &[]),
        ("hub-client", &[]),
    ]);
    assert_eq!(found, NONE);
}
