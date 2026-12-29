use std::cell::Cell;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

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

type Strings = fn(Option<&str>, &[(&str, &str)], &[&str]) -> Result<Edited, ProjectProblem>;

fn in_json(
    text: Option<&str>,
    set: &[(&str, &str)],
    unset: &[&str],
) -> Result<Edited, ProjectProblem> {
    let (set, unset) = own(set, unset);
    set_strings(text, "settings.json", "env", &set, &unset)
}

fn own(set: &[(&str, &str)], unset: &[&str]) -> (BTreeMap<String, String>, BTreeSet<String>) {
    let set = set
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()));
    (
        set.collect(),
        unset.iter().map(|key| key.to_string()).collect(),
    )
}

/// `text` becomes `with`, which the same change leaves alone.
fn becomes(edit: Strings, text: &str, set: &[(&str, &str)], unset: &[&str], with: &str) {
    let edited = edit(Some(text), set, unset);
    assert_eq!(edited, Ok(Edited::To(with.into())), "{text}");
    let again = edit(Some(with), set, unset);
    assert_eq!(again, Ok(Edited::Same), "{text}");
}

fn fails(edit: Strings, text: &str, why: &str) {
    for (set, unset) in [(&[("A", "1")][..], &[][..]), (&[], &["A"])] {
        let edited = edit(Some(text), set, unset);
        assert_eq!(edited, Err(ProjectProblem::Failed(why.into())), "{text}");
    }
}

/// Names and values that have to be written with care.
const HARD: [(&str, &str); 12] = [
    ("QUOTES", "a \"b\" 'c' \"\"\""),
    ("BACKSLASH", "C:\\new\\table\\"),
    ("LINES", "one\ntwo\r\n\tthree\n"),
    ("CONTROL", "\u{1}\u{8}\u{c}\u{1b}\u{1f}\u{7f}"),
    ("HASH", "a#b, c = { d } [e]"),
    ("CHINESE", "\u{8b8a}\u{6578} \u{1f600}"),
    ("EMPTY", ""),
    ("with space", "1"),
    ("with.dot", "2"),
    ("with/slash \"\\\u{7f}", "3"),
    ("\u{540d}\u{7a31}", "4"),
    ("quotes", "another than QUOTES"),
];

#[test]
fn json_strings_come() {
    let new = "{\n  \"env\": {\n    \"A\": \"1\",\n    \"B\": \"2\"\n  }\n}\n";
    let both = [("A", "1"), ("B", "2")];
    assert_eq!(in_json(None, &both, &["C"]), to(new));
    assert_eq!(in_json(Some(new), &both, &["C"]), Ok(Edited::Same));
    for (text, with) in [
        ("{}", "{\n  \"env\": {\n    \"A\": \"1\"\n  }\n}"),
        (
            "{\n  \"z\": 1\n}\n",
            "{\n  \"z\": 1,\n  \"env\": {\n    \"A\": \"1\"\n  }\n}\n",
        ),
        (
            "{\n  \"env\": {},\n  \"z\": 1\n}\n",
            "{\n  \"env\": {\n    \"A\": \"1\"\n  },\n  \"z\": 1\n}\n",
        ),
        // Neither the order of the keys, the odd spaces nor the numbers change.
        (
            "{\n  \"z\" : 1.50,\n  \"env\": {\n    \"Z\" :  \"\\u0041\",\n    \"B\": \"x\"\n  },\n  \"a\": [1,2]\n}\n",
            "{\n  \"z\" : 1.50,\n  \"env\": {\n    \"Z\" :  \"\\u0041\",\n    \"B\": \"x\",\n    \"A\": \"1\"\n  },\n  \"a\": [1,2]\n}\n",
        ),
        // Line ends of Windows, tabs, no line end at the end.
        (
            "{\r\n\t\"env\": {\r\n\t\t\"B\": \"x\"\r\n\t}\r\n}",
            "{\r\n\t\"env\": {\r\n\t\t\"B\": \"x\",\r\n\t\t\"A\": \"1\"\r\n\t}\r\n}",
        ),
        (
            "{\"z\":1,\"env\":{\"B\":\"x\"}}",
            "{\"z\":1,\"env\":{\"B\":\"x\",\"A\": \"1\"}}",
        ),
        // Only the value of one that is there.
        (
            "{ \"env\": { \"A\" :\"0\" , \"B\": \"x\" } }",
            "{ \"env\": { \"A\" :\"1\" , \"B\": \"x\" } }",
        ),
    ] {
        becomes(in_json, text, &[("A", "1")], &[], with);
    }
    for odd in [
        "1",
        "1.50",
        "true",
        "null",
        "[\"1\"]",
        "{\"x\": {\"y\": 1}}",
    ] {
        let text = format!("{{\"env\": {{\"A\": {odd}, \"B\": 2}}}}");
        let with = "{\"env\": {\"A\": \"1\", \"B\": 2}}";
        becomes(in_json, &text, &[("A", "1")], &[], with);
    }
}

#[test]
fn json_strings_go() {
    let text = "{\n  \"env\": {\n    \"A\": \"1\",\n    \"B\": \"2\",\n    \"C\": \"3\"\n  },\n  \"z\": 1\n}\n";
    let with = "{\n  \"env\": {\n    \"A\": \"1\",\n    \"C\": \"3\"\n  },\n  \"z\": 1\n}\n";
    becomes(in_json, text, &[], &["B", "none"], with);
    let with = "{\n  \"env\": {\n    \"A\": \"9\",\n    \"D\": \"4\"\n  },\n  \"z\": 1\n}\n";
    becomes(in_json, text, &[("A", "9"), ("D", "4")], &["B", "C"], with);
    becomes(in_json, text, &[], &["A", "B", "C"], "{\n  \"z\": 1\n}\n");
    // The object stays where it is when all that was in it is replaced.
    let with = "{\n  \"env\": {\n    \"D\": \"4\"\n  },\n  \"z\": 1\n}\n";
    becomes(in_json, text, &[("D", "4")], &["A", "B", "C"], with);
    // The file stays, even with nothing in it.
    becomes(in_json, "{\"env\": {\"A\": \"1\"}}\n", &[], &["A"], "{}\n");
}

#[test]
fn json_strings_that_are_right() {
    let same = Ok(Edited::Same);
    for text in [
        "{\"env\": {\"A\": \"1\"}}",
        "{\"env\": {\"\\u0041\": \"\\u0031\"}}",
    ] {
        assert_eq!(in_json(Some(text), &[("A", "1")], &["B"]), same, "{text}");
        assert_eq!(in_json(Some(text), &[], &[]), same, "{text}");
    }
    assert_eq!(in_json(None, &[], &[]), same);
    assert_eq!(in_json(None, &[], &["A"]), same);
    for text in [
        "{}",
        "{\"env\": {}}",
        "{\"env\": {\"a\": \"1\"}}",
        "{\"A\": \"1\"}",
    ] {
        assert_eq!(in_json(Some(text), &[], &["A"]), same, "{text}");
    }
}

#[test]
fn json_strings_are_escaped() {
    for text in [None, Some("{\"z\":1}"), Some("{\"env\": {\"EMPTY\": 1}}")] {
        let Ok(Edited::To(now)) = in_json(text, &HARD, &[]) else {
            panic!("{text:?}");
        };
        let file: serde_json::Value = serde_json::from_str(&now).unwrap();
        let there: BTreeMap<String, String> = serde_json::from_value(file["env"].clone()).unwrap();
        assert_eq!(there, own(&HARD, &[]).0);
        assert_eq!(in_json(Some(&now), &HARD, &[]), Ok(Edited::Same));
        let names = HARD.map(|(name, _)| name);
        let gone = in_json(Some(&now), &[], &names);
        assert!(matches!(gone, Ok(Edited::To(_))), "{gone:?}");
    }
}

#[test]
fn json_strings_have_no_place() {
    for text in [
        "",
        "{\"env\": {\"T\": \"fake-secret\"}",
        "[{\"T\": \"fake-secret\"}]",
        "\"fake-secret\"",
        "{ // fake-secret\n}",
        "{\"env\": {\"T\": \"fake-secret\",}}",
    ] {
        fails(in_json, text, "settings.json could not be read as JSON");
    }
    for there in ["[\"fake-secret\"]", "\"fake-secret\"", "null"] {
        let text = format!("{{\"env\": {there}}}");
        fails(in_json, &text, "env in settings.json is not an object");
    }
    for text in [
        "{\"env\": {\"T\": \"fake-secret\", \"T\": \"2\"}}",
        "{\"env\": {}, \"\\u0065nv\": {\"T\": \"fake-secret\"}}",
        "{\"z\": [{\"x\": \"fake-secret\", \"x\": 1}]}",
    ] {
        fails(in_json, text, "settings.json has the same key twice");
    }
}

fn in_toml(
    text: Option<&str>,
    set: &[(&str, &str)],
    unset: &[&str],
) -> Result<Edited, ProjectProblem> {
    let (set, unset) = own(set, unset);
    set_table_strings(text, "config.toml", ["policy", "set"], &set, &unset)
}

/// `B` is added to `text`, which gives `with`, and taken out again.
fn comes_and_goes(text: &str, with: &str) {
    becomes(in_toml, text, &[("B", "2")], &[], with);
    becomes(in_toml, with, &[], &["B"], text);
}

#[test]
fn toml_strings_come_and_go() {
    for (text, with) in [
        // A table with a header.
        (
            "[policy.set]\n  A = \"1\" # one\n\n# z\n[z]\nx = 1\n",
            "[policy.set]\n  A = \"1\" # one\n  B = \"2\"\n\n# z\n[z]\nx = 1\n",
        ),
        (
            "[ policy . \"set\" ]\r\nA = [\r\n  1,\r\n]\r\n[policy.set.T]\r\nx = 1\r\n",
            "[ policy . \"set\" ]\r\nA = [\r\n  1,\r\n]\r\nB = \"2\"\r\n[policy.set.T]\r\nx = 1\r\n",
        ),
        (
            "[policy.set]\nA = \"1\"",
            "[policy.set]\nA = \"1\"\nB = \"2\"",
        ),
        // An inline one.
        (
            "[policy]\nset = { A = \"1\" } # c\ninherit = \"all\"\n",
            "[policy]\nset = { A = \"1\", B = \"2\" } # c\ninherit = \"all\"\n",
        ),
        (
            "policy.set = {A = \"1\"}\n[z]\nx = 1\n",
            "policy.set = {A = \"1\", B = \"2\"}\n[z]\nx = 1\n",
        ),
        // Dotted keys, also apart from each other.
        (
            "[policy]\n  set.A = \"1\" # c\n  inherit = \"all\"\n\n[z]\n",
            "[policy]\n  set.A = \"1\" # c\n  set.B = \"2\"\n  inherit = \"all\"\n\n[z]\n",
        ),
        (
            "policy . set . A = \"1\"\ny = 1\npolicy.set.C = \"3\"\nx = 1\n[z]\n",
            "policy . set . A = \"1\"\ny = 1\npolicy.set.C = \"3\"\npolicy.set.B = \"2\"\nx = 1\n[z]\n",
        ),
        (
            "policy.set.A = \"1\"",
            "policy.set.A = \"1\"\npolicy.set.B = \"2\"",
        ),
        // All of it in one.
        (
            "policy = { inherit = \"all\", set = { A = \"1\" } }\n[z]\n",
            "policy = { inherit = \"all\", set = { A = \"1\", B = \"2\" } }\n[z]\n",
        ),
        (
            "policy = { set.A = \"1\", inherit = \"all\" }\n",
            "policy = { set.A = \"1\", set.B = \"2\", inherit = \"all\" }\n",
        ),
        (
            "policy = { x = 1 # c, d\n , set.A = \"1\" }\n",
            "policy = { x = 1 # c, d\n , set.A = \"1\", set.B = \"2\" }\n",
        ),
        (
            "policy = { set.A = \"#1\", inherit = \"a, b\", set.C = \"3\" }\n",
            "policy = { set.A = \"#1\", inherit = \"a, b\", set.C = \"3\", set.B = \"2\" }\n",
        ),
        (
            "policy = { inherit = \"all\" }\n[z]\n",
            "policy = { inherit = \"all\", set = { B = \"2\" } }\n[z]\n",
        ),
        (
            "policy = {\n  inherit = \"all\", # why\n  set = {\n    A = \"1\",\n  },\n}\n",
            "policy = {\n  inherit = \"all\", # why\n  set = {\n    A = \"1\", B = \"2\",\n  },\n}\n",
        ),
        // Not there: at the end, whatever is before.
        ("z = 1", "z = 1\n\n[policy.set]\nB = \"2\""),
        (
            "[z]\r\nx = 1\r\n",
            "[z]\r\nx = 1\r\n\r\n[policy.set]\r\nB = \"2\"\r\n",
        ),
        (
            "# mine\n[policy]\ninherit = \"all\"\n\n[z]\nx = 1\n",
            "# mine\n[policy]\ninherit = \"all\"\n\n[z]\nx = 1\n\n[policy.set]\nB = \"2\"\n",
        ),
        (
            "policy.inherit = \"all\"\n[z]\nx = 1\n",
            "policy.inherit = \"all\"\n[z]\nx = 1\n\n[policy.set]\nB = \"2\"\n",
        ),
    ] {
        comes_and_goes(text, with);
    }
    let new = "[policy.set]\nA = \"1\"\nB = \"2\"\n";
    assert_eq!(in_toml(None, &[("A", "1"), ("B", "2")], &["C"]), to(new));
    // Only tables in it, which have no header above them.
    let tables = "[policy.set.A]\nx = 1\n";
    let with = format!("{tables}\n[policy.set]\nB = \"2\"\n");
    becomes(in_toml, tables, &[("B", "2")], &[], &with);
    // The file stays, even with nothing in it.
    becomes(in_toml, new, &[], &["A", "B"], "");
}

#[test]
fn toml_strings_in_an_empty_table() {
    for (text, with) in [
        (
            "[policy.set] # c\n# more\n\n[z]\n",
            "[policy.set] # c\nA = \"1\"\n# more\n\n[z]\n",
        ),
        ("[policy.set]", "[policy.set]\nA = \"1\""),
        ("[policy]\nset = {}\n", "[policy]\nset = { A = \"1\" }\n"),
        ("policy = {  }\n", "policy = { set = { A = \"1\" } }\n"),
        (
            "policy = { set = {} }\n",
            "policy = { set = { A = \"1\" } }\n",
        ),
        (
            "policy.set = { # c\n}\n",
            "policy.set = { # c\nA = \"1\" }\n",
        ),
    ] {
        becomes(in_toml, text, &[("A", "1")], &[], with);
    }
}

#[test]
fn toml_strings_that_are_the_last() {
    for (text, left) in [
        (
            "a = 1\n\n# about\n[policy.set]\n# why\nA = \"1\" # one\n\n[z]\n",
            "a = 1\n\n# about\n# why\n# one\n\n[z]\n",
        ),
        (
            "[policy]\ninherit = \"all\"\nset = { A = \"1\" } # c\n",
            "[policy]\ninherit = \"all\"\n# c\n",
        ),
        ("[policy]\nset = { A = \"1\" }\n", "[policy]\n"),
        ("[policy]\nset.A = \"1\"\n", "[policy]\n"),
        ("policy.set = { A = \"1\" }\nz = 1\n", "z = 1\n"),
        ("policy.set.A = \"1\"\nz = 1\n", "z = 1\n"),
        (
            "policy = { set = { A = \"#1\" }, inherit = \"all\" }\n",
            "policy = { inherit = \"all\" }\n",
        ),
        (
            "policy = { inherit = \"all\", set.A = \"1\" }\n",
            "policy = { inherit = \"all\" }\n",
        ),
        (
            "policy = { set = { A = \"1\" } } # c\nz = 1\n",
            "# c\nz = 1\n",
        ),
        ("policy = { set.A = \"1\" }\nz = 1\n", "z = 1\n"),
        ("[policy.set.A]\nx = 1\n[policy.set.A.y]\n[z]\n", "[z]\n"),
    ] {
        becomes(in_toml, text, &[], &["A"], left);
    }
    // Several at once, in and out.
    let text = "policy = { set.A = \"1\", set.B = \"2\", x = 1, set.C = \"3\", set.D = \"4\" }\n";
    let with = "policy = { set.B = \"2\", x = 1 }\n";
    becomes(in_toml, text, &[], &["A", "C", "D"], with);
    let with = "policy = { set.B = \"9\", x = 1, set.E = \"5\" }\n";
    let set = [("B", "9"), ("E", "5")];
    becomes(in_toml, text, &set, &["A", "C", "D"], with);
    // The table stays where it is when all that was in it is replaced.
    let text = "[policy.set]\nA = \"1\"\n\n[z]\n";
    let with = "[policy.set]\nB = \"2\"\n\n[z]\n";
    becomes(in_toml, text, &[("B", "2")], &["A"], with);
}

#[test]
fn toml_strings_in_place_of_something_else() {
    for odd in [
        "1",
        "1.50",
        "true",
        "2026-12-29",
        "[ 1, # c\n 2 ]",
        "{ x = 1 }",
        "'0'",
        "\"\"\"\n0\"\"\"",
    ] {
        for (before, after) in [
            ("[policy.set]\nA = ", " # c\nB = 2\n"),
            ("[policy]\nset = { A = ", ", B = 2 }\n"),
            ("policy = { set.A = ", " }\n"),
        ] {
            let text = format!("{before}{odd}{after}");
            let with = format!("{before}\"1\"{after}");
            becomes(in_toml, &text, &[("A", "1")], &[], &with);
        }
    }
    for (text, with) in [
        (
            "[policy.set.A]\nx = 1\n\n[z]\n",
            "\n[z]\n\n[policy.set]\nA = \"1\"\n",
        ),
        (
            "[policy.set]\nB = 2\n[policy.set.A]\nx = 1\n",
            "[policy.set]\nB = 2\nA = \"1\"\n",
        ),
        (
            "[policy.set] # c\nA.x = 1\nA.y = 2\n",
            "[policy.set] # c\nA = \"1\"\n",
        ),
        (
            "[[policy.set.A]]\nx = 1\n[[policy.set.A]]\nx = 2\n[z]\n",
            "[z]\n\n[policy.set]\nA = \"1\"\n",
        ),
        (
            "[policy]\nset.A.x = 1\nset.B = 2\n",
            "[policy]\nset.B = 2\nset.A = \"1\"\n",
        ),
        (
            "policy = { set = { A.x = 1, B = 2, A.y = 3 } }\n",
            "policy = { set = { B = 2, A = \"1\" } }\n",
        ),
        (
            "policy = { set.A.x = 1 }\n",
            "policy = { set = { A = \"1\" } }\n",
        ),
    ] {
        becomes(in_toml, text, &[("A", "1")], &[], with);
    }
}

#[test]
fn toml_strings_that_are_right() {
    let same = Ok(Edited::Same);
    for text in [
        "[policy.set]\nA = '1'\n",
        "[policy]\nset = { \"\\u0041\" = \"\\u0031\" }\n",
        "policy = { set.A = \"\"\"1\"\"\" }\n",
    ] {
        assert_eq!(in_toml(Some(text), &[("A", "1")], &["B"]), same, "{text}");
        assert_eq!(in_toml(Some(text), &[], &[]), same, "{text}");
    }
    assert_eq!(in_toml(None, &[], &[]), same);
    assert_eq!(in_toml(None, &[], &["A"]), same);
    for text in [
        "",
        "# mine\n",
        "A = \"1\"\n",
        "[policy]\nA = \"1\"\n",
        "[policy.set]\n",
        "[policy.set]\na = \"1\"\n",
        "policy = {}\n",
        "policy = { set = {}, A = \"1\" }\n",
        "policy = { set.a = \"1\" }\n",
    ] {
        assert_eq!(in_toml(Some(text), &[], &["A"]), same, "{text}");
    }
}

#[test]
fn toml_strings_are_escaped() {
    for text in [
        "",
        "[policy.set]\nEMPTY = 1\n",
        "[policy]\nset = { EMPTY = 1 }\n",
        "policy.set.EMPTY = 1\n",
        "policy = { set.EMPTY = 1 }\n",
        "policy = { x = 1 }\n",
    ] {
        let Ok(Edited::To(now)) = in_toml(Some(text), &HARD, &[]) else {
            panic!("{text}");
        };
        let file: ::toml::Table = ::toml::from_str(&now).unwrap();
        let there = file["policy"]["set"].clone().try_into();
        let there: BTreeMap<String, String> = there.unwrap();
        assert_eq!(there, own(&HARD, &[]).0, "{text}");
        assert_eq!(in_toml(Some(&now), &HARD, &[]), Ok(Edited::Same));
        let names = HARD.map(|(name, _)| name);
        let gone = in_toml(Some(&now), &[], &names);
        assert!(matches!(gone, Ok(Edited::To(_))), "{gone:?}");
    }
}

#[test]
fn toml_strings_have_no_place() {
    for text in [
        "T = \"fake-secret",
        "T = \"fake-secret\"\nT = 1\n",
        "[policy.set]\nT = \"fake-secret\"\n[policy.set]\n",
        "policy = { x = \"fake-secret\" }\n[policy.set]\n",
    ] {
        fails(in_toml, text, "config.toml could not be read as TOML");
    }
    for text in [
        "policy = \"fake-secret\"\n",
        "[[policy]]\nT = \"fake-secret\"\n",
    ] {
        fails(in_toml, text, "policy in config.toml is not a table");
    }
    for text in [
        "policy.set = [\"fake-secret\"]\n",
        "[policy]\nset = \"fake-secret\"\n",
        "policy = { set = 1 }\n",
        "[[policy.set]]\nT = \"fake-secret\"\n",
    ] {
        fails(in_toml, text, "policy.set in config.toml is not a table");
    }
    // A comment that would go too, or be about something else.
    for text in [
        "policy.set = { # why\n  A = \"fake-secret\" }\n",
        "policy = { x = 1, set = { A = \"fake-secret\" # why\n } }\n",
        "policy.set = { A = \"fake-secret\", # why\n  B = \"2\" }\n",
        "policy = { # why\n  set.A = \"fake-secret\" }\n",
        "policy = { set.A = \"fake-secret\" # why, that\n, set.B = \"2\" }\n",
    ] {
        let why = "config.toml could not be changed safely";
        let edited = in_toml(Some(text), &[], &["A"]);
        assert_eq!(edited, Err(ProjectProblem::Failed(why.into())), "{text}");
    }
}

/// Of a plugin whose dotted keys are on both sides of another one.
#[test]
fn toml_plugins_between_each_other() {
    let text = "plugins = { b.x = 1, \"jira~\" = { enabled = true }, b.y = 2 }\n";
    assert_eq!(toml(text, &[]), Err(ProjectProblem::Unreadable));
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
