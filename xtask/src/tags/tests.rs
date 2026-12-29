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
