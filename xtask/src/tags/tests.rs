use super::*;

fn uses(crates: &[&str]) -> Option<BTreeSet<String>> {
    Some(crates.iter().map(|name| name.to_string()).collect())
}

#[test]
fn tags_are_read_per_binary() {
    let tags = parse(
        r#"
        [plugin_flows]
        uses = ["hub-sessions", "hub-plugins"]

        [serve]
        uses = ["hub-cli"]
        runs_the_executable = "starts the built alweice-hub"

        [user_path]
        may_be_empty = "cfg(unix): no test on Windows"
        areas = ["files"]
        "#,
    )
    .unwrap();
    assert_eq!(
        tags,
        Tags::from([
            (
                "plugin_flows".to_string(),
                Tag {
                    uses: uses(&["hub-plugins", "hub-sessions"]),
                    ..Tag::default()
                }
            ),
            (
                "serve".to_string(),
                Tag {
                    uses: uses(&["hub-cli"]),
                    runs_the_executable: true,
                    may_be_empty: false,
                }
            ),
            (
                "user_path".to_string(),
                Tag {
                    may_be_empty: true,
                    ..Tag::default()
                }
            ),
        ])
    );
}

#[test]
fn a_tag_that_cannot_be_read_names_its_key() {
    for (tags, error) in [
        ("[a]\nuses = \"hub-core\"", "a.uses is not a list of texts"),
        ("[a]\nuses = [1]", "a.uses is not a list of texts"),
        (
            "[a]\nruns_the_executable = true",
            "a.runs_the_executable is not a reason",
        ),
    ] {
        assert_eq!(parse(tags), Err(error.to_string()), "{tags}");
    }
}

#[test]
fn a_crate_without_tags_has_none() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(read(root.path(), "hub-files"), Ok(Tags::new()));
}

/// A workspace of hub-core, with `tests` and these tags, and hub-plugins.
fn workspace(tests: &[&str], tags: &str) -> Workspace {
    let targets: Vec<_> = tests
        .iter()
        .map(|test| serde_json::json!({"name": test, "kind": ["test"]}))
        .collect();
    let package = |name: &str, targets: &[serde_json::Value]| {
        serde_json::json!({
            "id": name,
            "name": name,
            "manifest_path": format!("/repo/crates/{name}/Cargo.toml"),
            "dependencies": [],
            "targets": targets,
        })
    };
    let metadata = serde_json::json!({
        "workspace_members": ["hub-core", "hub-plugins"],
        "packages": [package("hub-core", &targets), package("hub-plugins", &[])],
    });
    Workspace::parse(&metadata.to_string(), "/repo")
        .unwrap()
        .with_tags(|name| parse(if name == "hub-core" { tags } else { "" }))
        .unwrap()
}

#[test]
fn an_untagged_binary_fails() {
    let tagged = "[basic]\nuses = [\"hub-plugins\"]\n";
    assert_eq!(problems(&workspace(&["basic"], tagged)), [""; 0]);
    assert_eq!(
        problems(&workspace(&["basic", "events"], tagged)),
        ["hub-core::events: not in crates/hub-core/tests/tags.toml"]
    );
    for no_uses in ["[basic]\nmay_be_empty = \"why\"", "[basic]\nuses = []"] {
        assert_eq!(
            problems(&workspace(&["basic"], no_uses)),
            ["hub-core::basic: no `uses` in crates/hub-core/tests/tags.toml"]
        );
    }
}

#[test]
fn a_tag_without_a_binary_fails() {
    assert_eq!(
        problems(&workspace(&[], "[gone]\nuses = [\"hub-plugins\"]")),
        ["hub-core::gone: in crates/hub-core/tests/tags.toml, but there is no such test"]
    );
    assert_eq!(
        problems(&workspace(&["basic"], "[basic]\nuses = [\"hub-plugin\"]")),
        [
            "hub-core::basic: uses hub-plugin in crates/hub-core/tests/tags.toml, but there is \
             no such crate"
        ]
    );
}
