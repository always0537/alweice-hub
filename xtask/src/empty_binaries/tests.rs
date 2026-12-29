use super::*;

/// What `cargo nextest list -p hub-platform --test user_path --test volume --message-format json`
/// printed with 0.9.154 on Windows, without the paths and `rust-build-meta`.
const LIST: &str = include_str!("../../testdata/nextest-list.json");

fn binaries(tests: &[&str]) -> Binaries {
    let tests = tests.iter().map(|test| test.to_string()).collect();
    BTreeMap::from([("hub-platform".to_string(), tests)])
}

#[test]
fn empty_binaries_fail_unless_listed() {
    let check = |tests: &[&str], tags: &str| {
        let allowed = BTreeMap::from([("hub-platform".to_string(), may_be_empty(tags).unwrap())]);
        problems(LIST, &binaries(tests), &allowed).unwrap()
    };
    let no_tests = |test: &str| {
        format!(
            "hub-platform::{test}: no tests (list it in crates/hub-platform/tests/tags.toml if \
             that is right)"
        )
    };
    assert_eq!(check(&["volume"], ""), [""; 0]);
    assert_eq!(check(&["user_path", "volume"], ""), [no_tests("user_path")]);
    assert_eq!(
        check(
            &["user_path", "volume"],
            "[user_path]\nmay_be_empty = \"cfg(unix)\"\nareas = [\"files\"]\n"
        ),
        [""; 0]
    );
    assert_eq!(
        check(&["user_path"], "[user_path]\nareas = [\"files\"]\n"),
        [no_tests("user_path")]
    );
    // Not in the list at all.
    assert_eq!(check(&["gone"], ""), [no_tests("gone")]);

    let ignored = LIST.replace("\"ignored\": false", "\"ignored\": true");
    assert_eq!(
        problems(&ignored, &binaries(&["volume"]), &BTreeMap::new()),
        Ok(vec![])
    );
}

#[test]
fn the_binaries_that_may_be_empty() {
    let names = ["hub-client", "hub-platform"];
    let all = names.map(|name| (name.to_string(), Vec::new())).into();
    let allowed = read_allowed(&crate::repo_root(), &all).unwrap();
    assert!(allowed["hub-client"].contains("production"));
    assert!(allowed["hub-platform"].contains("user_path"));
}

#[test]
fn finds_the_binaries_with_only_ignored_tests() {
    let found = |list: &str| find_ignored(list, &binaries(&["volume"])).unwrap();
    let volume = BTreeSet::from(["hub-platform::volume".to_string()]);
    let none = BTreeSet::new();
    let all_run = found(LIST);
    assert_eq!(
        (&all_run.only_ignored, &all_run.none_ignored),
        (&none, &volume)
    );
    let ignored = found(&LIST.replace("\"ignored\": false", "\"ignored\": true"));
    assert_eq!(
        (&ignored.only_ignored, &ignored.none_ignored),
        (&volume, &none)
    );
    let mixed = found(&LIST.replacen("\"ignored\": false", "\"ignored\": true", 1));
    assert_eq!(mixed, Found::default());
}
