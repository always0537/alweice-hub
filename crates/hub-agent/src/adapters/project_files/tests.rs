use std::cell::Cell;
use std::collections::BTreeMap;

use tempfile::TempDir;

use super::*;
use crate::adapters::testing::{link, tree};

const MARKET: &str = "@alweice-hub-a1b2c3";

fn wanted(all: &[(&str, bool)]) -> BTreeMap<String, bool> {
    let all = all.iter();
    all.map(|(name, on)| (format!("{name}{MARKET}"), *on))
        .collect()
}

fn json(text: &str, all: &[(&str, bool)]) -> Result<Edited, ProjectProblem> {
    // `~` is the Hub's marketplace in every text here.
    let text = text.replace('~', MARKET);
    set_members(Some(&text), "enabledPlugins", MARKET, &wanted(all))
}

fn toml(text: &str, all: &[(&str, bool)]) -> Result<Edited, ProjectProblem> {
    set_tables(Some(&text.replace('~', MARKET)), MARKET, &wanted(all))
}

fn to(text: &str) -> Result<Edited, ProjectProblem> {
    Ok(Edited::To(text.replace('~', MARKET)))
}

type Edit = fn(&str, &[(&str, bool)]) -> Result<Edited, ProjectProblem>;

/// `text` with `jira` on is `with`, and is as it was once that is taken out again.
fn there_and_back(edit: Edit, text: &str, with: &str) {
    assert_eq!(edit(text, &[("jira", true)]), to(with), "{text}");
    assert_eq!(edit(with, &[("jira", true)]), Ok(Edited::Same), "{text}");
    assert_eq!(edit(with, &[]), to(text), "{text}");
}

#[test]
fn a_new_file() {
    let all = wanted(&[("jira", true), ("wiki", false)]);
    let new = "{\n  \"enabledPlugins\": {\n    \"jira~\": true,\n    \"wiki~\": false\n  }\n}\n";
    assert_eq!(set_members(None, "enabledPlugins", MARKET, &all), to(new));
    assert_eq!(json(new, &[]), Ok(Edited::Gone));
    let new = "[plugins.\"jira~\"]\nenabled = true\n\n[plugins.\"wiki~\"]\nenabled = false\n";
    assert_eq!(set_tables(None, MARKET, &all), to(new));
    assert_eq!(toml(new, &[]), Ok(Edited::Gone));

    let none = BTreeMap::new();
    let same = Ok(Edited::Same);
    assert_eq!(set_members(None, "enabledPlugins", MARKET, &none), same);
    assert_eq!(set_tables(None, MARKET, &none), same);
}

#[test]
fn json_is_changed_in_place() {
    for (text, with) in [
        // Neither the order of the keys nor the odd spaces change.
        (
            "{\n  \"z\": 1,\n  \"enabledPlugins\": {\n    \"b@team\" : true,\n    \"a@team\": false\n  },\n  \"a\": [1,2]\n}\n",
            "{\n  \"z\": 1,\n  \"enabledPlugins\": {\n    \"b@team\" : true,\n    \"a@team\": false,\n    \"jira~\": true\n  },\n  \"a\": [1,2]\n}\n",
        ),
        // Line ends of Windows, tabs, no line end at the end.
        (
            "{\r\n\t\"z\": 1.50\r\n}",
            "{\r\n\t\"z\": 1.50,\r\n\t\"enabledPlugins\": {\r\n\t\t\"jira~\": true\r\n\t}\r\n}",
        ),
        (
            "{\"z\":1}",
            "{\"z\":1,\"enabledPlugins\": {\"jira~\": true}}",
        ),
        (
            "{ \"z\": \"a, \\\"} é\" }",
            "{ \"z\": \"a, \\\"} é\", \"enabledPlugins\": {\"jira~\": true} }",
        ),
    ] {
        there_and_back(json, text, with);
    }
    // One of the user's that is empty is laid out as the rest, and goes with the last setting.
    let text = "{\n    \"enabledPlugins\": {},\n    \"z\": 1\n}\n";
    let with = "{\n    \"enabledPlugins\": {\n        \"jira~\": true\n    },\n    \"z\": 1\n}\n";
    assert_eq!(json(text, &[("jira", true)]), to(with));
    assert_eq!(json(with, &[]), to("{\n    \"z\": 1\n}\n"));
    let filled = "{\n  \"enabledPlugins\": {\n    \"jira~\": true\n  }\n}";
    assert_eq!(json("{}", &[("jira", true)]), to(filled));
    // Nothing of the Hub's was in it.
    assert_eq!(json("{}", &[]), Ok(Edited::Same));
}

#[test]
fn json_members_come_and_go() {
    let text = "{\"enabledPlugins\": {\n  \"old~\": true,\n\n  \"a@team\": true,\n  \"jira~\": true,\n  \"b@team\": [ 1 ]\n}}";
    let now = "{\"enabledPlugins\": {\n\n  \"a@team\": true,\n  \"jira~\": false,\n  \"b@team\": [ 1 ],\n  \"wiki~\": true\n}}";
    assert_eq!(json(text, &[("jira", false), ("wiki", true)]), to(now));
    let none = "{\"enabledPlugins\": {\n\n  \"a@team\": true,\n  \"b@team\": [ 1 ]\n}}";
    assert_eq!(json(now, &[]), to(none));
    // Whatever stood there for it.
    let odd = "{\"enabledPlugins\": {\"jira~\": [\"1.0\"]}}";
    let right = "{\"enabledPlugins\": {\"jira~\": true}}";
    assert_eq!(json(odd, &[("jira", true)]), to(right));
}

#[test]
fn json_names() {
    let change = |text: &str, add: &[&str], take: &[&str]| {
        let own = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        change_names(Some(text), "exclude", &own(add), &own(take))
    };
    let new = change_names(None, "exclude", &["jira".to_string()], &[]);
    let one = "{\n  \"exclude\": [\n    \"jira\"\n  ]\n}\n";
    assert_eq!(new, to(one));
    assert_eq!(change(one, &[], &["jira"]), Ok(Edited::Gone));
    let two = "{\n  \"exclude\": [\n    \"jira\",\n    \"wiki\"\n  ]\n}\n";
    assert_eq!(change(one, &["wiki"], &[]), to(two));
    assert_eq!(change(two, &[], &["wiki"]), to(one));

    let text = "{ \"exclude\": [\"own\", \"x\"], \"b\": 1, \"a\": 2 }";
    let with = "{ \"exclude\": [\"own\", \"x\", \"jira\"], \"b\": 1, \"a\": 2 }";
    assert_eq!(change(text, &["jira"], &[]), to(with));
    assert_eq!(change(with, &[], &["jira"]), to(text));
    // One of two that are the same.
    let twice = "{ \"exclude\": [\"jira\", \"jira\"] }";
    let once = "{ \"exclude\": [\"jira\"] }";
    assert_eq!(change(twice, &[], &["jira"]), to(once));
    assert_eq!(names(Some(text), "exclude").unwrap(), ["own", "x"]);
    assert!(names(Some("{}"), "exclude").unwrap().is_empty());
    for odd in ["{\"exclude\": \"jira\"}", "{\"exclude\": [1]}", "[]"] {
        assert_eq!(change(odd, &["x"], &[]), Err(ProjectProblem::Unreadable));
    }
}

#[test]
fn json_that_makes_no_sense() {
    for text in [
        "",
        "{",
        "[]",
        "1",
        "{ // why\n}",
        "{\"a\": 1,}",
        "{\"enabledPlugins\": []}",
        "{\"enabledPlugins\": null}",
        "{\"a\": 1, \"b\": 2, \"\\u0061\": 3}",
        "{\"b\": [{\"x\": 1, \"x\": 1}]}",
        "{\"enabledPlugins\": {\"a@team\": true, \"a@team\": false}}",
    ] {
        let edited = json(text, &[("jira", true)]);
        assert_eq!(edited, Err(ProjectProblem::Unreadable), "{text}");
    }
}

#[test]
fn toml_is_changed_in_place() {
    for (text, with) in [
        (
            "# mine\nz = 1 # odd\na   = \"x\"\n\n[plugins.\"own@team\"]\nenabled = true\n",
            "# mine\nz = 1 # odd\na   = \"x\"\n\n[plugins.\"own@team\"]\nenabled = true\n\n[plugins.\"jira~\"]\nenabled = true\n",
        ),
        (
            "[x]\r\n\ty = 1\r\n# end\r\n",
            "[x]\r\n\ty = 1\r\n# end\r\n\r\n[plugins.\"jira~\"]\r\nenabled = true\r\n",
        ),
        ("z = 1", "z = 1\n\n[plugins.\"jira~\"]\nenabled = true"),
        (
            "z = 1\n\n",
            "z = 1\n\n\n[plugins.\"jira~\"]\nenabled = true\n",
        ),
        (
            "a.x = 1\nb = 2\na.y = 3\nplugins.\"own@team\".enabled = true\n",
            "a.x = 1\nb = 2\na.y = 3\nplugins.\"own@team\".enabled = true\n\n[plugins.\"jira~\"]\nenabled = true\n",
        ),
        (
            "plugins = { \"own@team\" = { enabled = true } } # one\n",
            "plugins = { \"own@team\" = { enabled = true }, \"jira~\" = { enabled = true } } # one\n",
        ),
        (
            "plugins = { \"own@team\".enabled = true }\n",
            "plugins = { \"own@team\".enabled = true, \"jira~\" = { enabled = true } }\n",
        ),
    ] {
        there_and_back(toml, text, with);
    }
}

#[test]
fn toml_plugins_come_and_go() {
    // Comments are the user's, wherever they are.
    let text = "# top\n\n# about jira\n[plugins.\"jira~\"] # here\n# why\nenabled = true # on\n\n# about b\n[plugins.\"b@team\"]\nenabled = false\n";
    let off = text.replace("enabled = true", "enabled = false");
    assert_eq!(toml(text, &[("jira", false)]), to(&off));
    let none = "# top\n\n# about jira\n# here\n# why\n# on\n\n# about b\n[plugins.\"b@team\"]\nenabled = false\n";
    assert_eq!(toml(text, &[]), to(none));

    for (text, left) in [
        // Every way it can be written.
        (
            "[plugins]\n\"jira~\" = { enabled = true }\nother = { x = 1 }\n",
            "[plugins]\nother = { x = 1 }\n",
        ),
        (
            "a = 1\n[plugins]\n\"jira~\" = { enabled = true }\n",
            "a = 1\n",
        ),
        ("a = 1\n[plugins]\n\"jira~\".enabled = true\n", "a = 1\n"),
        (
            "a = 1\nplugins.\"jira~\".enabled = true\nb = 2\n",
            "a = 1\nb = 2\n",
        ),
        (
            "a = 1\nplugins = { \"jira~\" = { enabled = true } }\n",
            "a = 1\n",
        ),
        (
            "plugins = { \"jira~\" = { enabled = true }, b = { x = 1 } }\n",
            "plugins = { b = { x = 1 } }\n",
        ),
        (
            "[plugins.\"jira~\"]\nenabled = true\nmore = [\n  1,\n]\n[plugins.\"jira~\".sub]\nx = 1\n[z]\n",
            "[z]\n",
        ),
        // Two in a row, and a table in between.
        (
            "[plugins.\"jira~\"]\nenabled = true\n\n[plugins.\"old~\"]\nenabled = true\n\n[z]\n",
            "\n[z]\n",
        ),
    ] {
        assert_eq!(toml(text, &[]), to(left), "{text}");
    }
    // Only comments are left: they are something.
    let text = "# mine\n[plugins.\"jira~\"]\nenabled = true\n";
    assert_eq!(toml(text, &[]), to("# mine\n"));
    let text = "[plugins]\n\"jira~\".enabled = true\n";
    assert_eq!(toml(text, &[]), Ok(Edited::Gone));
    assert_eq!(toml("\n", &[]), Ok(Edited::Same));

    // Without the setting, or with an odd one.
    for odd in ["", "enabled = \"yes\"\n"] {
        let text = format!("[plugins.\"jira~\"]\n{odd}");
        let right = "[plugins.\"jira~\"]\nenabled = true\n";
        assert_eq!(toml(&text, &[("jira", true)]), to(right), "{odd}");
    }
}

#[test]
fn toml_that_makes_no_sense() {
    for text in [
        "a = ",
        "plugins = 1\n",
        "[[plugins]]\nx = 1\n",
        "a = 1\na = 2\n",
        "[plugins.\"b@team\"]\n[plugins.\"b@team\"]\n",
    ] {
        let edited = toml(text, &[("jira", true)]);
        assert_eq!(edited, Err(ProjectProblem::Unreadable), "{text}");
    }
    let odd = "[[plugins.\"jira~\"]]\nx = 1\n";
    assert_eq!(toml(odd, &[]), Err(ProjectProblem::Unreadable));
}

/// A project of its own, with the folder `f` in it.
fn project() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    fs::create_dir_all(root.join("f")).unwrap();
    (dir, root)
}

fn names_of(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<String> = names.collect();
    names.sort();
    names
}

#[test]
fn a_file_comes_and_goes() {
    let (dir, root) = project();
    let project = Project::new(&root, dir.path());
    let write = |text: &str| {
        let text = text.to_string();
        project.change("f/x", &move |_| Ok(Edited::To(text.clone())))
    };
    // What an earlier change left goes with the next.
    fs::write(root.join("f/.alweice-hub-1"), "old").unwrap();
    fs::create_dir_all(root.join("f/.alweice-hub-2/x")).unwrap();
    assert_eq!(write("one"), Ok(Changed::Written(true)));
    assert_eq!(write("two"), Ok(Changed::Written(false)));
    assert_eq!(fs::read_to_string(root.join("f/x")).unwrap(), "two");
    assert_eq!(names_of(&root.join("f")), ["x"]);
    assert_eq!(
        project.change("f/x", &|_| Ok(Edited::Same)),
        Ok(Changed::Same)
    );
    assert_eq!(
        project.change("f/x", &|_| Ok(Edited::Gone)),
        Ok(Changed::Gone)
    );
    assert!(names_of(&root.join("f")).is_empty());

    assert_eq!(
        project.make_folder("f/a/b"),
        Ok(vec!["f/a".into(), "f/a/b".into()])
    );
    assert_eq!(project.make_folder("f/a/b"), Ok(Vec::new()));
    assert_eq!(project.remove_empty("f/a"), Ok(false));
    assert_eq!(project.remove_empty("f/a/b"), Ok(true));
    assert_eq!(project.remove_empty("f/a"), Ok(true));
    assert_eq!(project.remove_empty("f/a"), Ok(true));
}

/// A write that failed halfway leaves the user's file under another name.
#[test]
fn what_the_user_had_is_never_deleted() {
    let (dir, root) = project();
    let project = Project::new(&root, dir.path());
    let old = root.join("f").join(old_name("f/x"));
    fs::write(&old, "mine").unwrap();
    fs::write(root.join("f").join(tmp_name()), "new").unwrap();
    let write = |rel: &str| project.change(rel, &|_| Ok(Edited::To("new".into())));
    // The file is not made anew without it.
    for _ in 0..2 {
        let Err(ProjectProblem::Failed(why)) = write("f/x") else {
            panic!("written");
        };
        let name = old.file_name().unwrap().to_str().unwrap().to_string();
        let gone = "f/x is gone after a failed write; what it held is in";
        assert_eq!(why, format!("{gone} f/{name}"));
        assert_eq!(names_of(&root.join("f")), [name]);
    }
    assert_eq!(write("f/other"), Ok(Changed::Written(true)));
    // Another one has the name by now.
    fs::write(root.join("f/x"), "other").unwrap();
    assert!(!put_back(&old, &root.join("f/x")));
    assert_eq!(write("f/x"), Ok(Changed::Written(false)));
    assert_eq!(fs::read_to_string(&old).unwrap(), "mine");
    fs::remove_file(root.join("f/x")).unwrap();
    assert!(put_back(&old, &root.join("f/x")));
    assert_eq!(fs::read_to_string(root.join("f/x")).unwrap(), "mine");
}

#[test]
fn what_cannot_be_a_setting() {
    let (dir, root) = project();
    let project = Project::new(&root, dir.path());
    fs::create_dir(root.join("f/folder")).unwrap();
    fs::write(root.join("f/large"), vec![b' '; MAX_FILE as usize + 1]).unwrap();
    fs::write(root.join("f/binary"), [0xff, 0xfe]).unwrap();
    for name in ["f/folder", "f/large", "f/binary"] {
        assert_eq!(
            project.read(name),
            Err(ProjectProblem::Unreadable),
            "{name}"
        );
    }
    assert_eq!(project.read("f/none"), Ok(None));
}

#[test]
fn someone_else_writes_too() {
    let (dir, root) = project();
    let project = Project::new(&root, dir.path());
    let file = root.join("f/x");
    let asked = Cell::new(0);
    // As the Hub decides, the user saves: for the first `times`.
    let change = |times: usize| {
        asked.set(0);
        project.change("f/x", &|text| {
            asked.set(asked.get() + 1);
            if asked.get() <= times {
                fs::write(&file, format!("{{\"user\": {}}}", asked.get())).unwrap();
            }
            set_members(text, "enabledPlugins", MARKET, &wanted(&[("jira", true)]))
        })
    };
    // It appears; both are in it then.
    assert_eq!(change(1), Ok(Changed::Written(false)));
    let both = "{\"user\": 1, \"enabledPlugins\": {\"jira~\": true}}".replace('~', MARKET);
    assert_eq!(fs::read_to_string(&file).unwrap(), both);
    // It changes.
    fs::write(&file, "{\"user\": 0}").unwrap();
    assert_eq!(change(2), Ok(Changed::Written(false)));
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        both.replace('1', "2").replace("a2b2", "a1b2")
    );
    // It never stops.
    fs::write(&file, "{\"user\": 0}").unwrap();
    assert_eq!(change(usize::MAX), Err(ProjectProblem::Busy));
    assert_eq!(fs::read_to_string(&file).unwrap(), "{\"user\": 3}");
    assert_eq!(names_of(&root.join("f")), ["x"]);

    // Nor is what someone wrote meanwhile deleted.
    let text = "{\"enabledPlugins\": {\"jira~\": true}}".replace('~', MARKET);
    fs::write(&file, text).unwrap();
    asked.set(0);
    let gone = project.change("f/x", &|text| {
        asked.set(asked.get() + 1);
        if asked.get() == 1 {
            fs::write(&file, "{\"user\": 1}").unwrap();
        }
        set_members(text, "enabledPlugins", MARKET, &BTreeMap::new())
    });
    assert_eq!(gone, Ok(Changed::Same));
    assert_eq!(fs::read_to_string(&file).unwrap(), "{\"user\": 1}");
}

#[test]
fn a_link_is_not_followed() {
    let link_error = Err(ProjectProblem::Link);
    // Each part of the way in turn: a folder above, the folder, the file.
    for at in ["a", "a/b", "a/b/x"] {
        let (dir, root) = project();
        let outside = dir.path().join("outside");
        fs::create_dir_all(outside.join("b/.alweice-hub-1")).unwrap();
        fs::create_dir_all(outside.join(".alweice-hub-1")).unwrap();
        for file in ["x", "b/x", "secret"] {
            fs::write(outside.join(file), "{\"enabledPlugins\": {}}").unwrap();
        }
        let target = match at {
            "a/b/x" => outside.join("x"),
            _ => outside.clone(),
        };
        let link_at = root.join(at);
        fs::create_dir_all(link_at.parent().unwrap()).unwrap();
        if !link(&target, &link_at) {
            continue;
        }
        let before = tree(&outside);
        let project = Project::new(&root, dir.path());
        assert_eq!(project.read("a/b/x"), Err(ProjectProblem::Link), "{at}");
        for edited in [Edited::To("new".into()), Edited::Gone, Edited::Same] {
            let changed = project.change("a/b/x", &move |_| Ok(edited.clone()));
            assert_eq!(changed, Err(ProjectProblem::Link), "{at}");
        }
        if at != "a/b/x" {
            assert_eq!(project.make_folder("a/b/c"), Err(ProjectProblem::Link));
            assert_eq!(project.names_in("a/b"), Err(ProjectProblem::Link));
            assert_eq!(project.remove_empty("a/b"), Err(ProjectProblem::Link));
            assert_eq!(project.sweep("a/b"), link_error, "{at}");
        }
        assert_eq!(tree(&outside), before, "{at}");
    }
}

#[test]
fn a_link_that_comes_meanwhile() {
    for has_file in [false, true] {
        let (dir, root) = project();
        let outside = dir.path().join("outside");
        fs::create_dir(&outside).unwrap();
        if has_file {
            fs::write(root.join("f/x"), "old").unwrap();
            fs::write(outside.join("x"), "old").unwrap();
        }
        let before = tree(&outside);
        let project = Project::new(&root, dir.path());
        let changed = project.change("f/x", &|_| {
            if fs::symlink_metadata(root.join("f")).unwrap().is_dir() {
                fs::remove_dir_all(root.join("f")).unwrap();
                assert!(link(&outside, &root.join("f")));
            }
            Ok(Edited::To("new".into()))
        });
        assert_eq!(changed, Err(ProjectProblem::Link));
        assert_eq!(tree(&outside), before);
    }
}
