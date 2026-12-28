use serde_json::json;

use super::super::folder::tests::{link, write};
use super::*;

/// The entry of a plugin called `demo` in a folder of its own.
fn entry(overrides: Value) -> Entry {
    let Value::Object(overrides) = overrides else {
        panic!("{overrides}");
    };
    Entry {
        name: "demo".into(),
        description: None,
        version: None,
        source: Source::Path("plugins/demo".into()),
        overrides,
    }
}

/// A plugin folder with these files.
fn plugin(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (rel, text) in files {
        write(dir.path(), rel, text);
    }
    dir
}

fn look(files: &[(&str, &str)], overrides: Value) -> Result<Found, String> {
    inspect(plugin(files).path(), &entry(overrides))
}

fn skill(name: &str, path: &str) -> SkillDir {
    SkillDir {
        name: name.into(),
        path: path.into(),
    }
}

#[test]
fn what_can_be_installed() {
    let found = look(
        &[
            (
                MANIFEST,
                r#"{"name":"other","version":"1.2.0","description":"From the plugin","author":{}}"#,
            ),
            ("skills/b/SKILL.md", "---\nname: b\n---\nHi"),
            ("skills/a/SKILL.md", "no front matter"),
            ("skills/notes/README.md", ""),
            ("skills/README.md", ""),
            ("README.md", ""),
        ],
        json!({}),
    )
    .unwrap();
    assert!(found.can_install());
    assert_eq!(
        found,
        Found {
            version: Some("1.2.0".into()),
            description: Some("From the plugin".into()),
            skills: vec![skill("a", "skills/a"), skill("b", "skills/b")],
            mcp: BTreeMap::new(),
            extras: vec![],
            claude_only_text: false,
        }
    );

    for text in [
        r#"{"mcpServers":{"one":{"command":"x"}}}"#,
        r#"{"one":{"command":"x"}}"#,
    ] {
        let dir = plugin(&[(MCP_FILE, text)]);
        let mut entry = entry(json!({}));
        entry.version = Some("3".into());
        entry.description = Some("From the marketplace".into());
        let found = inspect(dir.path(), &entry).unwrap();
        assert!(found.can_install());
        assert_eq!(found.mcp, [("one".into(), json!({"command": "x"}))].into());
        assert_eq!(found.version.as_deref(), Some("3"));
        assert_eq!(found.description.as_deref(), Some("From the marketplace"));
    }

    let found = look(&[("SKILL.md", "")], json!({})).unwrap();
    assert!(found.can_install());
    assert_eq!(found.skills, [skill("demo", "")]);

    let nothing = look(&[("README.md", ""), ("skills/x.md", "")], json!({})).unwrap();
    assert!(!nothing.can_install());
}

#[test]
fn skills_and_servers_are_listed_in_three_places() {
    let found = look(
        &[
            (
                MANIFEST,
                r#"{"skills":"./more/","mcpServers":{"both":{"from":"manifest"},"own":{}}}"#,
            ),
            (
                MCP_FILE,
                r#"{"both":{"from":"file"},"all":{"from":"file"}}"#,
            ),
            (
                "servers.json",
                r#"{"mcpServers":{"all":{"from":"entry"},"last":{}}}"#,
            ),
            ("skills/a/SKILL.md", ""),
            ("more/b/SKILL.md", ""),
            ("more/c/SKILL.md", ""),
            ("one/d/SKILL.md", ""),
            ("one/e/SKILL.md", ""),
            ("SKILL.md", ""),
        ],
        json!({
            "skills": ["./one/d", "./skills/a", "./not-there"],
            "mcpServers": "./servers.json",
        }),
    )
    .unwrap();
    assert!(found.can_install());
    assert_eq!(
        found.skills,
        [
            skill("a", "skills/a"),
            skill("b", "more/b"),
            skill("c", "more/c"),
            skill("d", "one/d"),
        ]
    );
    let from = |from: &str| json!({"from": from});
    assert_eq!(
        found.mcp,
        [
            ("all".into(), from("entry")),
            ("both".into(), from("manifest")),
            ("last".into(), json!({})),
            ("own".into(), json!({})),
        ]
        .into()
    );
}

#[test]
fn every_extra_is_found() {
    let files: [(&str, Extra); 9] = [
        ("agents/x/y.md", "agents"),
        ("hooks/hooks.json", "hooks"),
        ("commands/x.md", "commands"),
        (".lsp.json", "LSP servers"),
        ("output-styles/x.md", "output styles"),
        ("themes/x.json", "themes"),
        ("monitors/x.json", "monitors"),
        ("workflows/x.md", "workflows"),
        ("bin/x", "programs"),
    ];
    for (file, extra) in files {
        let found = look(&[("skills/a/SKILL.md", ""), (file, "{}")], json!({})).unwrap();
        assert_eq!(found.extras, [extra], "{file}");
        assert!(!found.can_install());
    }

    let fields: [(&str, Extra); 11] = [
        ("agents", "agents"),
        ("hooks", "hooks"),
        ("commands", "commands"),
        ("lspServers", "LSP servers"),
        ("outputStyles", "output styles"),
        ("themes", "themes"),
        ("monitors", "monitors"),
        ("workflows", "workflows"),
        ("channels", "channels"),
        ("userConfig", "settings"),
        ("dependencies", "dependencies"),
    ];
    for (field, extra) in fields {
        for value in [json!("./x"), json!(["x"]), json!({"x": 1})] {
            let fields = json!({ field: value });
            let in_entry = look(&[], fields.clone()).unwrap();
            assert_eq!(in_entry.extras, [extra], "{fields}");
            let in_manifest = look(&[(MANIFEST, &fields.to_string())], json!({})).unwrap();
            assert_eq!(in_manifest.extras, [extra], "{fields}");
        }
        for value in [json!(""), json!([]), json!({}), json!(null)] {
            let fields = json!({ field: value });
            assert!(look(&[], fields.clone()).unwrap().extras.is_empty());
            let in_manifest = look(&[(MANIFEST, &fields.to_string())], json!({})).unwrap();
            assert!(in_manifest.extras.is_empty(), "{fields}");
        }
    }

    for (field, extra) in [("themes", "themes"), ("monitors", "monitors")] {
        for (value, extras) in [(json!("./x"), vec![extra]), (json!([]), vec![])] {
            let fields = json!({"experimental": { field: value, "evals": "./evals" }});
            let in_entry = look(&[], fields.clone()).unwrap();
            assert_eq!(in_entry.extras, extras, "{fields}");
            let in_manifest = look(&[(MANIFEST, &fields.to_string())], json!({})).unwrap();
            assert_eq!(in_manifest.extras, extras, "{fields}");
        }
    }

    for servers in [
        json!("./x.mcpb"),
        json!("https://example.com/x.json"),
        json!(["./x.json"]),
    ] {
        let found = look(&[], json!({"mcpServers": servers})).unwrap();
        assert_eq!(found.extras, ["MCP bundles"], "{servers}");
    }

    let with_hooks = "---\nname: a\nhooks:\n  Stop: []\n---\n";
    let found = look(&[("skills/a/SKILL.md", with_hooks)], json!({})).unwrap();
    assert_eq!(found.extras, ["hooks"]);

    let all: Vec<(&str, &str)> = files.iter().map(|(file, _)| (*file, "")).collect();
    let mut order: Vec<Extra> = files.iter().map(|(_, extra)| *extra).collect();
    order.extend(["channels", "MCP bundles"]);
    let found = look(
        &all,
        json!({"channels": [1], "mcpServers": 1, "agents": "x"}),
    )
    .unwrap();
    assert_eq!(found.extras, order);
}

const IN_PLUGIN: &str = r#"{"s":{"command":"uv","args":["${CLAUDE_PLUGIN_ROOT}/more/b/s.py"]}}"#;

/// What is said of a plugin with these files that lists `more/b` as a skill too, if it is there.
fn extras_of(files: &[(&str, &str)]) -> Vec<Extra> {
    look(files, json!({"skills": "./more/b"})).unwrap().extras
}

#[test]
fn a_moved_skill_that_looks_in_the_plugin_is_refused() {
    let text = "Run ${CLAUDE_PLUGIN_ROOT}/scripts/x.py";
    for file in ["SKILL.md", "more/b/SKILL.md"] {
        for text in [text, "Read ../shared/x.md"] {
            assert_eq!(extras_of(&[(file, text)]), ["shared files"], "{file}");
        }
        assert_eq!(extras_of(&[(file, "Read x.md")]), [""; 0], "{file}");
    }
    let deeper = [("skills/group/b/SKILL.md", text)];
    let found = look(&deeper, json!({"skills": "./skills/group/b"})).unwrap();
    assert_eq!(found.extras, ["shared files"]);
}

#[test]
fn a_server_that_looks_in_the_plugin_is_refused_with_a_moved_skill() {
    let up = r#"{"s":{"command":"uv","args":["../s.py"]}}"#;
    for file in ["SKILL.md", "more/b/SKILL.md"] {
        for servers in [IN_PLUGIN, up] {
            let files = [(file, ""), (MCP_FILE, servers)];
            assert_eq!(extras_of(&files), ["shared files"], "{file} {servers}");
        }
        let elsewhere = r#"{"s":{"command":"uvx","args":["server"]}}"#;
        assert_eq!(extras_of(&[(file, ""), (MCP_FILE, elsewhere)]), [""; 0]);
    }
}

#[test]
fn a_skill_in_place_that_may_look_in_a_moved_one_is_refused() {
    let files = [
        ("skills/a/SKILL.md", "Read ../../more/b/r.md"),
        ("more/b/SKILL.md", ""),
        ("more/b/r.md", ""),
    ];
    assert_eq!(extras_of(&files), ["shared files"]);
}

#[test]
fn nothing_is_refused_when_no_skill_moves() {
    let text = "Read ../b/r.md, ../../docs/z.md and ${CLAUDE_PLUGIN_ROOT}/x.md";
    let files = [
        ("skills/a/SKILL.md", text),
        ("skills/b/SKILL.md", ""),
        (MCP_FILE, IN_PLUGIN),
    ];
    assert_eq!(extras_of(&files), [""; 0]);
}

#[test]
fn an_empty_folder_is_no_extra() {
    let dir = plugin(&[("skills/a/SKILL.md", "")]);
    for name in ["agents", "hooks/deeper", "commands", "bin"] {
        std::fs::create_dir_all(dir.path().join(name)).unwrap();
    }
    write(dir.path(), "themes", "a file, not a folder");
    let found = inspect(dir.path(), &entry(json!({}))).unwrap();
    assert!(found.can_install(), "{:?}", found.extras);
}

#[test]
fn a_root_plugin_has_only_the_listed_skills() {
    let dir = plugin(&[
        ("skills/a/SKILL.md", ""),
        ("skills/b/SKILL.md", ""),
        ("SKILL.md", ""),
    ]);
    let mut entry = entry(json!({"skills": ["./skills/b"]}));
    entry.source = Source::Path(String::new());
    let skills = |entry: &Entry| inspect(dir.path(), entry).unwrap().skills;
    assert_eq!(skills(&entry), [skill("b", "skills/b")]);
    entry.overrides = Map::new();
    let both = [skill("a", "skills/a"), skill("b", "skills/b")];
    assert_eq!(skills(&entry), both);
}

#[test]
fn claude_only_text_is_noticed() {
    let look = |text: &str| look(&[("skills/a/SKILL.md", text)], json!({})).unwrap();
    for text in [
        "Fix $ARGUMENTS",
        "Run ${CLAUDE_SKILL_DIR}/x.py",
        "Log: !`git log`",
        "---\nname: a\ncontext: fork\n---\n",
        "\u{feff}---\r\ncontext: \"fork\" # alone\r\n---\r\n",
    ] {
        let found = look(text);
        assert!(found.claude_only_text, "{text}");
        assert!(found.can_install(), "{text}");
    }
    for text in [
        "---\nname: a\n---\nUse `git log`!",
        "---\nmetadata:\n  context: fork\n  hooks: x\n---\n",
        "---\nname: a\n---\ncontext: fork\nhooks: x\n",
        "context: fork\n",
    ] {
        let found = look(text);
        assert!(!found.claude_only_text, "{text}");
        assert!(found.can_install(), "{text}");
    }
}

#[test]
fn a_skill_that_is_not_utf_8_is_read() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "skills/a/SKILL.md",
        b"\xa4\xa4 $ARGUMENTS".as_slice(),
    );
    let found = inspect(dir.path(), &entry(json!({}))).unwrap();
    assert!(found.claude_only_text && found.can_install());
}

#[test]
fn a_plugin_that_cannot_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let missing = inspect(&dir.path().join("x"), &entry(json!({}))).unwrap_err();
    assert_eq!(missing, "the plugin's folder does not exist");

    let none = json!({});
    for (file, text, overrides, why) in [
        (MANIFEST, "{", &none, "plugin.json is not valid JSON"),
        (MANIFEST, "[]", &none, "plugin.json is not a JSON object"),
        (MCP_FILE, "{", &none, ".mcp.json is not valid JSON"),
        (
            MCP_FILE,
            r#"{"mcpServers":[]}"#,
            &none,
            "mcpServers in .mcp.json",
        ),
        (MCP_FILE, r#"{"x":1}"#, &none, "x in .mcp.json"),
        (
            MANIFEST,
            r#"{"skills":"../out"}"#,
            &none,
            "../out in .claude-plugin/plugin.json",
        ),
        (
            MANIFEST,
            r#"{"skills":["/etc"]}"#,
            &none,
            "/etc in .claude-plugin/plugin.json",
        ),
        (
            MANIFEST,
            r#"{"skills":{"a":1}}"#,
            &none,
            "skills in .claude-plugin/plugin.json",
        ),
        (
            MANIFEST,
            r#"{"mcpServers":"../x.json"}"#,
            &none,
            "../x.json in",
        ),
        (
            "x.json",
            "{",
            &json!({"mcpServers": "./x.json"}),
            "x.json is not valid JSON",
        ),
        (
            "x",
            "",
            &json!({"mcpServers": "./y.json"}),
            "y.json does not exist",
        ),
        (
            "x",
            "",
            &json!({"skills": "../out"}),
            "../out in marketplace.json",
        ),
    ] {
        let said = look(&[(file, text)], overrides.clone()).unwrap_err();
        assert!(said.contains(why), "{file} {text}: {said}");
    }
}

/// The file outside is not JSON: an error about its content would mean it was read.
#[test]
fn a_link_that_leads_out_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "out/SKILL.md", "secret");
    let out = dir.path().join("out");
    for (at, target) in [
        ("skills/a/SKILL.md", out.join("SKILL.md")),
        ("skills/a", out.clone()),
        (MANIFEST, out.join("SKILL.md")),
        (MCP_FILE, out.join("SKILL.md")),
        ("agents", out.clone()),
        ("skills/a/SKILL.md", out.join("nothing")),
    ] {
        let plugin = tempfile::tempdir().unwrap();
        if !link(&target, &plugin.path().join(at)) {
            continue;
        }
        let said = inspect(plugin.path(), &entry(json!({}))).unwrap_err();
        assert!(said.contains(at) && said.contains("is a link to"), "{said}");
    }

    let repo = tempfile::tempdir().unwrap();
    if link(&out, &repo.path().join("plugins/demo")) {
        let said = inspect(&repo.path().join("plugins/demo"), &entry(json!({}))).unwrap_err();
        assert!(said.contains("outside its repository"), "{said}");
    }
}
