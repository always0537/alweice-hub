use super::super::folder::tests::{link, write};
use super::super::market::Source;
use super::*;

const MARKET: &str = "alweice-hub-01jhub";
const COMMIT: &str = "2de00883bd2be8b8578b46ab09baf2c8731376de";

fn entry(name: &str) -> Entry {
    Entry {
        name: name.into(),
        description: None,
        version: None,
        source: Source::Path("plugins/demo".into()),
        overrides: Map::new(),
    }
}

fn origin(name: &str) -> Marker {
    Marker {
        plugin: name.into(),
        marketplace: "01JMARKET".into(),
        marketplace_name: "qa".into(),
        commit: COMMIT.into(),
        packed_at: "2026-12-25T00:00:00Z".into(),
        hub: "01JHUB".into(),
        content: None,
    }
}

/// A plugin folder and a store, each in its own place.
struct Fixture {
    plugin: tempfile::TempDir,
    root: tempfile::TempDir,
}

impl Fixture {
    fn new(files: &[&str]) -> Fixture {
        let fixture = Fixture {
            plugin: tempfile::tempdir().unwrap(),
            root: tempfile::tempdir().unwrap(),
        };
        for file in files {
            fixture.write(file, file);
        }
        fixture
    }

    fn write(&self, rel: &str, text: &str) {
        write(self.plugin.path(), rel, text);
    }

    fn store(&self) -> PathBuf {
        self.root.path().join("store")
    }

    fn pack_as(&self, entry: &Entry, limits: &Limits) -> Result<(), String> {
        let dir = self.plugin.path();
        let found = inspect::inspect(dir, entry).unwrap();
        let origin = origin(&entry.name);
        package_within(dir, entry, &found, &self.store(), MARKET, &origin, limits)
    }

    fn pack(&self, name: &str) -> Result<(), String> {
        self.pack_as(&entry(name), &LIMITS)
    }

    /// The id of what would be packed as `entry`.
    fn id(&self, entry: &Entry) -> Result<String, String> {
        let dir = self.plugin.path();
        let found = inspect::inspect(dir, entry).unwrap();
        content_id(dir, entry, &entry.name, &found)
    }

    /// The marker of a packed plugin.
    fn marker(&self, name: &str) -> Marker {
        Marker::read(&self.store().join(PLUGINS).join(name)).unwrap()
    }

    /// The files of a packed plugin.
    fn packed(&self, name: &str) -> Vec<String> {
        files_in(&self.store().join(PLUGINS).join(name))
    }

    fn text(&self, rel: &str) -> String {
        fs::read_to_string(self.store().join(rel)).unwrap()
    }

    fn json(&self, rel: &str) -> Value {
        serde_json::from_str(&self.text(rel)).unwrap()
    }

    /// The names in the index.
    fn index(&self) -> Vec<String> {
        let index = self.json(INDEX);
        let plugins = index["plugins"].as_array().unwrap().iter();
        plugins
            .map(|plugin| plugin["name"].as_str().unwrap().to_string())
            .collect()
    }

    fn installed(&self) -> Vec<String> {
        let found = installed(&self.store()).into_iter();
        found.map(|plugin| plugin.marker.plugin).collect()
    }
}

fn files_in(root: &Path) -> Vec<String> {
    walk_no_follow(root)
        .map(Result::unwrap)
        .filter(|item| item.kind != EntryKind::Dir)
        .map(|item| item.rel)
        .collect()
}

#[test]
fn packs_a_plugin() {
    let fixture = Fixture::new(&[
        ".git/config",
        ".gitignore",
        ".codex-plugin/plugin.json",
        ".antigravity-plugin/plugin.json",
        ".gemini-plugin/x",
        ".claude-plugin/other.json",
        "plugin.json",
        "mcp.json",
        "mcp_config.json",
        "hooks.json",
        MARKER_FILE,
        "README.md",
        "servers/run.py",
        "servers/plugin.json",
        "vendor/lib/.git",
        "vendor/lib/x",
        "skills/a/SKILL.md",
        "skills/a/scripts/x.py",
        "skills/b/SKILL.md",
        "skills/README.md",
    ]);
    fixture.write(
        MANIFEST,
        r#"{"name":"other","version":"1.12.1","description":"Look at Jira","skills":"./skills"}"#,
    );
    fixture.write(MCP_FILE, r#"{"jira":{"command":"uvx"}}"#);
    let program = fixture.plugin.path().join("servers/run.py");
    hub_platform::set_unix_mode(&program, 0o755).unwrap();
    let read_only = fixture.plugin.path().join("README.md");
    let mut permissions = fs::metadata(&read_only).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&read_only, permissions).unwrap();

    fixture.pack("jira").unwrap();
    assert_eq!(
        fixture.packed("jira"),
        [
            MARKER_FILE,
            MANIFEST,
            ".gitignore",
            MCP_FILE,
            "README.md",
            "servers/plugin.json",
            "servers/run.py",
            "skills/README.md",
            "skills/a/SKILL.md",
            "skills/a/scripts/x.py",
            "skills/b/SKILL.md",
            "vendor/lib/x",
        ]
    );
    assert_eq!(
        fixture.text("plugins/jira/servers/run.py"),
        "servers/run.py"
    );
    // `None` on Windows.
    let mode = |path: &Path| hub_platform::unix_mode(&fs::metadata(path).unwrap());
    let copied = fixture.store().join("plugins/jira/servers/run.py");
    assert_eq!(mode(&copied), mode(&program));
    let copied = fixture.store().join("plugins/jira/README.md");
    assert!(!fs::metadata(copied).unwrap().permissions().readonly());
    assert_eq!(
        fixture.json("plugins/jira/.claude-plugin/plugin.json"),
        json!({"name": "jira", "version": "1.12.1", "description": "Look at Jira"})
    );
    assert_eq!(
        fixture.json("plugins/jira/.mcp.json"),
        json!({"mcpServers": {"jira": {"command": "uvx"}}})
    );
    assert_eq!(
        fixture.marker("jira"),
        Marker {
            content: Some(fixture.id(&entry("jira")).unwrap()),
            ..origin("jira")
        }
    );

    let other = Fixture {
        plugin: Fixture::new(&["skills/a/SKILL.md"]).plugin,
        root: fixture.root,
    };
    other.pack("Anc").unwrap();
    assert!(!other.packed("Anc").contains(&MCP_FILE.to_string()));
    assert_eq!(
        other.json(INDEX),
        json!({
            "name": MARKET,
            "owner": {"name": "Alweice Hub"},
            "plugins": [
                {"name": "Anc", "source": "./plugins/Anc", "version": "0.0.0-g2de0088"},
                {
                    "name": "jira",
                    "source": "./plugins/jira",
                    "version": "1.12.1",
                    "description": "Look at Jira",
                },
            ],
        })
    );
    assert_eq!(files_in(&other.store()).len(), 12 + 3 + 1);
}

#[test]
fn skills_end_up_in_one_place() {
    let listing = |skills: Value| {
        let mut entry = entry("demo");
        entry.overrides.insert("skills".into(), skills);
        entry
    };
    let files = [
        "skills/a/SKILL.md",
        "skills/b/SKILL.md",
        "skills/b/r.md",
        "skills/group/foo/SKILL.md",
        "skills/group/foo/x.md",
        "skills/group/README.md",
        "skills/group/unlisted/SKILL.md",
        "skills/group/unlisted/x.md",
        "more/bar/SKILL.md",
        "more/bar/deep/x.md",
        "more/README.md",
    ];
    let fixture = Fixture::new(&files);
    let mut only_listed = listing(json!(["./skills/a", "./skills/group/foo", "./more/bar"]));
    only_listed.source = Source::Path(String::new());
    fixture.pack_as(&only_listed, &LIMITS).unwrap();
    assert_eq!(
        fixture.packed("demo"),
        [
            MARKER_FILE,
            MANIFEST,
            "more/README.md",
            "skills/a/SKILL.md",
            "skills/b/r.md",
            "skills/bar/SKILL.md",
            "skills/bar/deep/x.md",
            "skills/foo/SKILL.md",
            "skills/foo/x.md",
            "skills/group/README.md",
            "skills/group/unlisted/x.md",
        ]
    );
    assert_eq!(
        fixture.text("plugins/demo/skills/foo/x.md"),
        "skills/group/foo/x.md"
    );
    assert_eq!(installed(&fixture.store())[0].skills, 3);

    let fixture = Fixture::new(&["SKILL.md", "scripts/x.py", "skills/notes.md", "plugin.json"]);
    fixture.pack("demo").unwrap();
    assert_eq!(
        fixture.packed("demo"),
        [
            MARKER_FILE,
            MANIFEST,
            "skills/demo/SKILL.md",
            "skills/demo/scripts/x.py",
            "skills/demo/skills/notes.md",
        ]
    );

    let fixture = Fixture::new(&["SKILL.md", "x.md", "skills/a/SKILL.md", "skills/b/SKILL.md"]);
    let mut root_and_one = listing(json!(["./", "./skills/a"]));
    root_and_one.source = Source::Path(String::new());
    fixture.pack_as(&root_and_one, &LIMITS).unwrap();
    assert_eq!(
        fixture.packed("demo"),
        [
            MARKER_FILE,
            MANIFEST,
            "skills/a/SKILL.md",
            "skills/demo/SKILL.md",
            "skills/demo/x.md",
        ]
    );
}

#[test]
fn files_a_skill_looks_up_are_where_it_looks() {
    let fixture = Fixture::new(&[
        "skills/shared/x.md",
        "skills/other-skill/SKILL.md",
        "skills/other-skill/references/y.md",
        "docs/z.md",
    ]);
    let up = [
        "../shared/x.md",
        "../other-skill/references/y.md",
        "../../docs/z.md",
    ];
    fixture.write("skills/a/SKILL.md", &format!("Read {}", up.join(", ")));
    fixture.pack("demo").unwrap();
    let skill = fixture.store().join("plugins/demo/skills/a");
    for file in up {
        let text = fs::read_to_string(skill.join(file)).unwrap();
        assert!(file.ends_with(text.trim_start_matches("skills/")), "{text}");
    }
}

#[test]
fn a_skill_finds_the_files_of_one_that_is_not_listed() {
    let fixture = Fixture::new(&["skills/b/SKILL.md", "skills/b/r.md"]);
    fixture.write("skills/a/SKILL.md", "Read ../b/r.md");
    let mut entry = entry("demo");
    entry.source = Source::Path(String::new());
    entry.overrides.insert("skills".into(), json!("./skills/a"));
    fixture.pack_as(&entry, &LIMITS).unwrap();
    assert_eq!(
        fixture.text("plugins/demo/skills/a/../b/r.md"),
        "skills/b/r.md"
    );
    assert!(
        !fixture
            .store()
            .join("plugins/demo/skills/b/SKILL.md")
            .exists()
    );
    assert_eq!(installed(&fixture.store())[0].skills, 1);
}

#[test]
fn a_plugin_without_a_version() {
    let fixture = Fixture::new(&["skills/a/SKILL.md"]);
    fixture.pack("demo").unwrap();
    assert_eq!(
        fixture.json("plugins/demo/.claude-plugin/plugin.json"),
        json!({"name": "demo", "version": "0.0.0-g2de0088"})
    );
    assert_eq!(installed(&fixture.store())[0].version, None);
}

#[test]
fn a_link_to_inside_is_packed_as_what_it_leads_to() {
    let fixture = Fixture::new(&["shared/x.md", "skills/a/SKILL.md"]);
    let plugin = fixture.plugin.path();
    if !link(&plugin.join("shared"), &plugin.join("skills/a/shared")) {
        return;
    }
    fixture.pack("demo").unwrap();
    assert_eq!(
        fixture.packed("demo"),
        [
            MARKER_FILE,
            MANIFEST,
            "shared/x.md",
            "skills/a/SKILL.md",
            "skills/a/shared/x.md",
        ]
    );
}

#[test]
fn a_pack_that_fails_leaves_nothing() {
    let assert_nothing = |fixture: &Fixture| {
        assert_eq!(fixture.installed(), [""; 0]);
        let left = children(&fixture.store()).unwrap_or_default();
        assert!(left.iter().all(|name| name == PLUGINS), "{left:?}");
        assert_eq!(files_in(&fixture.store().join(PLUGINS)), [""; 0]);
    };
    let small = |files, bytes| Limits { files, bytes };
    let fails = |fixture: &Fixture, limits: &Limits, why: &str| {
        let mut entry = entry("demo");
        entry.overrides.insert("skills".into(), json!("./more"));
        fs::create_dir_all(fixture.store().join(PLUGINS)).unwrap();
        let said = fixture.pack_as(&entry, limits).unwrap_err();
        assert!(said.contains(why), "{said}");
        assert_nothing(fixture);
    };

    let clash = Fixture::new(&["skills/a/SKILL.md", "more/A/SKILL.md"]);
    fails(&clash, &LIMITS, "two skills are called A");

    let one_place = Fixture::new(&["more/a/SKILL.md", "more/a/x.md", "skills/a/x.md"]);
    fails(&one_place, &LIMITS, "packed as skills/a/x.md");

    let three = Fixture::new(&["skills/a/SKILL.md", "x", "y"]);
    fails(&three, &small(2, 1_000), "more than 2 files");
    fails(&three, &small(3, 18), "more than 0 MB");
    three.pack_as(&entry("demo"), &small(3, 19)).unwrap();

    let out = tempfile::tempdir().unwrap();
    write(out.path(), "secret", "");
    let links_out = Fixture::new(&["skills/a/SKILL.md"]);
    if link(out.path(), &links_out.plugin.path().join("docs/out")) {
        fails(&links_out, &LIMITS, "docs/out is a link to outside");
    }

    let circle = Fixture::new(&["skills/a/SKILL.md"]);
    if link(circle.plugin.path(), &circle.plugin.path().join("x/y")) {
        fails(&circle, &small(50, 1_000_000), "more than 50 files");
    }

    // A folder where the index should be: packing itself works, the last step does not.
    let no_index = Fixture::new(&["skills/a/SKILL.md"]);
    fs::create_dir_all(no_index.store().join(INDEX).join("x")).unwrap();
    let said = no_index.pack("demo").unwrap_err();
    assert!(said.contains("index"), "{said}");
    assert_eq!(files_in(&no_index.store()), [""; 0]);
}

#[test]
fn a_plugin_with_extras_is_not_packed() {
    let fixture = Fixture::new(&["skills/a/SKILL.md", "agents/x.md"]);
    let said = fixture.pack("demo").unwrap_err();
    assert_eq!(said, "demo cannot be installed");
}

#[test]
fn an_installed_plugin_is_not_replaced() {
    let fixture = Fixture::new(&["skills/a/SKILL.md"]);
    fixture.pack("Jira").unwrap();
    fixture.write("new.md", "");
    let said = fixture.pack("jira").unwrap_err();
    assert_eq!(said, "jira is already installed");
    assert_eq!(fixture.installed(), ["Jira"]);
    assert!(!fixture.packed("Jira").contains(&"new.md".to_string()));
}

#[test]
fn lists_what_is_in_the_store() {
    let fixture = Fixture::new(&["skills/a/SKILL.md", "skills/b/SKILL.md"]);
    assert_eq!(installed(&fixture.store()), []);
    fixture.write("skills/b/SKILL.md", "Fix $ARGUMENTS");
    fixture.write(MCP_FILE, r#"{"one":{"command":"x"}}"#);
    fixture.write(MANIFEST, r#"{"version":"1.0","description":"Both"}"#);
    fixture.pack("jira").unwrap();
    let simple = Fixture {
        plugin: Fixture::new(&["skills/a/SKILL.md"]).plugin,
        root: fixture.root,
    };
    simple.pack("anc").unwrap();
    write(&simple.store(), "plugins/left/skills/a/SKILL.md", "");
    // A copy of another plugin's marker does not make this folder that plugin.
    let marker = json!(origin("jira")).to_string();
    write(&simple.store(), "plugins/copy/.alweice-hub.json", marker);

    let marker = |name: &str| simple.marker(name);
    let (anc, jira) = (marker("anc"), marker("jira"));
    // Not the plugin's folder as it is now.
    drop(simple.plugin);
    assert_eq!(
        installed(&simple.root.path().join("store")),
        [
            Installed {
                marker: anc,
                version: None,
                description: None,
                skills: 1,
                mcp: BTreeMap::new(),
                claude_only_text: false,
            },
            Installed {
                marker: jira,
                version: Some("1.0".into()),
                description: Some("Both".into()),
                skills: 2,
                mcp: [("one".into(), json!({"command": "x"}))].into(),
                claude_only_text: true,
            },
        ]
    );
}

#[test]
fn a_damaged_plugin_is_still_listed() {
    let fixture = Fixture::new(&["skills/a/SKILL.md"]);
    fixture.pack("demo").unwrap();
    for broken in ["{", "[]", "1", "{}", r#"{"mcpServers":1}"#] {
        write(&fixture.store(), "plugins/demo/.mcp.json", broken);
        write(
            &fixture.store(),
            "plugins/demo/.claude-plugin/plugin.json",
            broken,
        );
        assert_eq!(fixture.installed(), ["demo"], "{broken}");
    }
}

#[test]
fn the_index_follows_the_folders() {
    let fixture = Fixture::new(&["skills/a/SKILL.md"]);
    let store = fixture.store();
    let rebuild = || rebuild_index(&store, MARKET).unwrap();
    rebuild();
    let empty = json!({"name": MARKET, "owner": {"name": "Alweice Hub"}, "plugins": []});
    assert_eq!(fixture.json(INDEX), empty);

    fixture.pack("jira").unwrap();
    fixture.pack("anc").unwrap();
    let right = fixture.json(INDEX);
    assert_eq!(fixture.index(), ["anc", "jira"]);
    fs::remove_file(store.join(INDEX)).unwrap();
    rebuild();
    assert_eq!(fixture.json(INDEX), right);
    for wrong in [
        "{".to_string(),
        empty.to_string(),
        right.to_string().replace("jira", "gone"),
    ] {
        fs::write(store.join(INDEX), wrong).unwrap();
        rebuild();
        assert_eq!(fixture.json(INDEX), right);
    }

    fs::remove_dir_all(store.join(PLUGINS)).unwrap();
    rebuild();
    assert_eq!(fixture.json(INDEX), empty);
    assert_eq!(files_in(&store), [INDEX]);
}

#[test]
fn unpacks_a_plugin() {
    let fixture = Fixture::new(&["skills/a/SKILL.md"]);
    let store = fixture.store();
    fixture.pack("jira").unwrap();
    fixture.pack("anc").unwrap();
    write(&store, ".old-Jira/skills/a/SKILL.md", "");
    write(&store, ".old-anc/skills/a/SKILL.md", "");
    unpackage(&store, MARKET, "JIRA").unwrap();
    assert_eq!(names_in(&store), [".claude-plugin", ".old-anc", PLUGINS]);
    assert_eq!(fixture.installed(), ["anc"]);
    assert_eq!(fixture.index(), ["anc"]);
    assert!(!store.join("plugins/jira").exists());

    for name in ["jira", "../store", ""] {
        unpackage(&store, MARKET, name).unwrap();
        assert_eq!(fixture.installed(), ["anc"], "{name}");
    }

    let in_use = |_: &Path| Err(ErrorKind::PermissionDenied.into());
    unpackage_with(&store, MARKET, "anc", &in_use).unwrap();
    assert!(store.join("plugins/anc/skills").exists());
    assert!(!store.join("plugins/anc").join(MARKER_FILE).exists());
    assert_eq!(fixture.installed(), [""; 0]);
    assert_eq!(fixture.index(), [""; 0]);
    sweep(&store);
    assert!(!store.join("plugins/anc").exists());
}

#[test]
fn leftovers_are_swept() {
    let fixture = Fixture::new(&["skills/a/SKILL.md"]);
    let store = fixture.store();
    sweep(&store);
    assert!(!store.exists());

    fixture.pack("jira").unwrap();
    let whole = files_in(&store);
    write(&store, ".tmp-1/skills/a/SKILL.md", "");
    write(&store, ".tmp-2", "");
    write(&store, "plugins/anc/old.md", "");
    // It cannot be read, but it says a plugin was installed: not deleted on its own.
    write(&store, "plugins/odd/.alweice-hub.json", "{");
    sweep(&store);
    let mut left = files_in(&store);
    left.retain(|file| file != "plugins/odd/.alweice-hub.json");
    assert_eq!(left, whole);

    for name in ["anc", "odd"] {
        write(&store, &format!("plugins/{name}/old.md"), "");
        fixture.pack(name).unwrap();
        assert!(!fixture.packed(name).contains(&"old.md".to_string()));
    }
    assert_eq!(fixture.installed(), ["anc", "jira", "odd"]);
}

/// Packs `entry`, and says whether its id is the same from the plugin's folder, in the marker,
/// and from the store without that.
#[test]
fn says_when_a_plugin_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path();
    assert_eq!(is_gone(store, "demo"), Ok(true));
    write(store, "plugins/Demo/skills/a/SKILL.md", "left");
    assert_eq!(is_gone(store, "demo"), Ok(true));
    // It cannot be read, but is there.
    write(store, "plugins/Demo/.alweice-hub.json", "?");
    assert_eq!(is_gone(store, "demo"), Ok(false));
    assert!(installed(store).is_empty());
    assert_eq!(is_gone(store, "other"), Ok(true));
    // It would be put back.
    write(store, ".old-other/.alweice-hub.json", "?");
    assert_eq!(is_gone(store, "other"), Ok(false));

    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "plugins", "not a folder");
    assert!(is_gone(dir.path(), "demo").is_err());
}

fn assert_one_id(fixture: &Fixture, entry: &Entry) {
    fixture.pack_as(entry, &LIMITS).unwrap();
    let marker = fixture.marker(&entry.name);
    assert_eq!(marker.content, Some(fixture.id(entry).unwrap()));
    let old = Marker {
        content: None,
        ..marker.clone()
    };
    let path = format!("plugins/{}/{MARKER_FILE}", entry.name);
    write(&fixture.store(), &path, json!(old).to_string());
    assert_eq!(packed_id(&fixture.store(), &old).ok(), marker.content);
}

#[test]
fn one_id_for_the_same_content() {
    let versioned = Fixture::new(&["skills/a/SKILL.md", "docs/x.md", "z"]);
    versioned.write(MANIFEST, r#"{"version":"1.0.0","description":"Both"}"#);
    assert_one_id(&versioned, &entry("demo"));

    let program = Fixture::new(&["skills/a/SKILL.md", "run.sh"]);
    hub_platform::set_unix_mode(&program.plugin.path().join("run.sh"), 0o700).unwrap();
    assert_one_id(&program, &entry("demo"));

    let servers = Fixture::new(&["skills/a/SKILL.md"]);
    servers.write(MCP_FILE, r#"{"b":{"z":1,"command":"x"},"a":{}}"#);
    assert_one_id(&servers, &entry("demo"));

    let elsewhere = Fixture::new(&["more/bar/SKILL.md", "more/bar/x.md"]);
    let mut listed = entry("demo");
    listed.overrides.insert("skills".into(), json!("./more"));
    assert_one_id(&elsewhere, &listed);

    let one_skill = Fixture::new(&["SKILL.md", "scripts/x.py"]);
    assert_one_id(&one_skill, &entry("demo"));
    // It is packed under the name it has, whatever the list calls it now.
    let renamed = entry("DEMO");
    let dir = one_skill.plugin.path();
    let found = inspect::inspect(dir, &renamed).unwrap();
    let id = content_id(dir, &renamed, "demo", &found).unwrap();
    assert_eq!(id, one_skill.id(&entry("demo")).unwrap());
    assert_ne!(id, one_skill.id(&renamed).unwrap());
}

#[test]
fn the_id_changes_with_the_content() {
    let new = || {
        let fixture = Fixture::new(&["skills/a/SKILL.md", "x", "y"]);
        fixture.write(MANIFEST, r#"{"version":"1.0.0","description":"One"}"#);
        fixture
    };
    let mut ids = vec![new().id(&entry("demo")).unwrap()];
    assert_eq!(new().id(&entry("demo")).unwrap(), ids[0]);
    let changes: [&dyn Fn(&Fixture); 8] = [
        &|f| f.write("x", "other"),
        &|f| fs::rename(f.plugin.path().join("x"), f.plugin.path().join("w")).unwrap(),
        &|f| f.write("z", ""),
        // The same bytes, cut in another way.
        &|f| {
            f.write("x", "");
            f.write("y", "xy");
        },
        &|f| f.write(MANIFEST, r#"{"version":"1.0.1","description":"One"}"#),
        &|f| f.write(MANIFEST, r#"{"description":"One"}"#),
        &|f| f.write(MANIFEST, r#"{"version":"1.0.0","description":"Two"}"#),
        &|f| f.write(MCP_FILE, r#"{"jira":{"command":"x"}}"#),
    ];
    for change in changes {
        let fixture = new();
        change(&fixture);
        ids.push(fixture.id(&entry("demo")).unwrap());
    }
    let program = new();
    let path = program.plugin.path().join("x");
    hub_platform::set_unix_mode(&path, 0o755).unwrap();
    // `None` on Windows, where nothing says so.
    if hub_platform::unix_mode(&fs::metadata(&path).unwrap()).is_some() {
        ids.push(program.id(&entry("demo")).unwrap());
    }
    let different: std::collections::HashSet<&String> = ids.iter().collect();
    assert_eq!(different.len(), ids.len(), "{ids:?}");
}

#[test]
fn the_id_leaves_out_what_is_not_packed() {
    for manifest in [r#"{"version":"1.0.0"}"#, "{}"] {
        let fixture = Fixture::new(&["skills/a/SKILL.md", ".codex-plugin/x", ".git/HEAD"]);
        fixture.write(MANIFEST, manifest);
        let id = fixture.id(&entry("demo")).unwrap();
        fixture.write(".codex-plugin/x", "other");
        fixture.write(".codex-plugin/y", "");
        fixture.write(".git/HEAD", "other");
        assert_eq!(fixture.id(&entry("demo")).unwrap(), id);

        let contents = ["0000000", "1111111"].map(|commit| {
            let origin = Marker {
                commit: commit.into(),
                ..origin("demo")
            };
            let (dir, entry) = (fixture.plugin.path(), entry("demo"));
            let found = inspect::inspect(dir, &entry).unwrap();
            package(dir, &entry, &found, &fixture.store(), MARKET, &origin).unwrap();
            let marker = fixture.marker("demo");
            assert_eq!(marker.commit, commit);
            let from_store = packed_id(&fixture.store(), &marker).unwrap();
            assert_eq!(marker.content, Some(from_store));
            unpackage(&fixture.store(), MARKET, "demo").unwrap();
            marker.content
        });
        assert_eq!(contents, [Some(id.clone()), Some(id)]);
    }
}

#[test]
fn an_id_that_cannot_be_made() {
    let refused = |fixture: &Fixture, entry: &Entry, why: &str| {
        let said = fixture.id(entry).unwrap_err();
        assert!(said.contains(why), "{said}");
        assert_eq!(fixture.pack_as(entry, &LIMITS), Err(said));
    };
    let mut more = entry("demo");
    more.overrides.insert("skills".into(), json!("./more"));
    let clash = Fixture::new(&["skills/a/SKILL.md", "more/A/SKILL.md"]);
    refused(&clash, &more, "two skills are called A");

    let many = Fixture::new(&["skills/a/SKILL.md"]);
    for n in 0..LIMITS.files {
        many.write(&format!("docs/{n}"), "");
    }
    refused(&many, &entry("demo"), "more than 5000 files");

    let out = tempfile::tempdir().unwrap();
    write(out.path(), "secret", "");
    let links_out = Fixture::new(&["skills/a/SKILL.md"]);
    if link(out.path(), &links_out.plugin.path().join("docs/out")) {
        refused(&links_out, &entry("demo"), "is a link to outside");
    }
}

/// `jira` is packed, and `new.md` is in the plugin's folder in place of `old.md` since.
fn with_a_newer_one() -> Fixture {
    let fixture = Fixture::new(&["skills/a/SKILL.md", "old.md"]);
    fixture.pack("jira").unwrap();
    fs::remove_file(fixture.plugin.path().join("old.md")).unwrap();
    fixture.write("new.md", "");
    fixture
}

type Move<'a> = &'a dyn Fn(&Path, &Path) -> io::Result<()>;

/// Replaces the plugin `name` by what the marketplace calls `entry`.
fn replace_as(fixture: &Fixture, entry: &Entry, name: &str, move_to: Move) -> Result<(), String> {
    let dir = fixture.plugin.path();
    let found = inspect::inspect(dir, entry).unwrap();
    let origin = Marker {
        commit: "1111111bd2be8b8578b46ab09baf2c8731376de0".into(),
        ..origin(name)
    };
    let store = fixture.store();
    let done = replace_with(dir, entry, &found, &store, MARKET, &origin, move_to);
    done.map_err(|e| match e {
        NotReplaced::InUse => "in use".to_string(),
        NotReplaced::Failed(why) => why,
    })
}

fn bytes_in(root: &Path) -> Vec<(String, Vec<u8>)> {
    let read = |rel: String| {
        let bytes = fs::read(root.join(&rel)).unwrap();
        (rel, bytes)
    };
    files_in(root).into_iter().map(read).collect()
}

fn names_in(store: &Path) -> Vec<String> {
    let names = children(store).unwrap().into_iter();
    let mut names: Vec<String> = names.map(|name| name.into_string().unwrap()).collect();
    names.sort();
    names
}

const ONLY: [&str; 2] = [".claude-plugin", PLUGINS];

#[test]
fn replaces_a_plugin() {
    let fixture = with_a_newer_one();
    fixture.pack("anc").unwrap();
    let store = fixture.store();
    fixture.write(MANIFEST, r#"{"version":"2.0.0"}"#);
    // Left from an earlier time.
    write(&store, ".old-Jira/skills/a/SKILL.md", "");
    // The list has the name in another case now.
    replace_as(&fixture, &entry("JIRA"), "jira", &move_folder).unwrap();
    assert_eq!(fixture.installed(), ["anc", "jira"]);
    assert_eq!(
        fixture.packed("jira"),
        [MARKER_FILE, MANIFEST, "new.md", "skills/a/SKILL.md"]
    );
    let marker = fixture.marker("jira");
    assert_eq!(marker.commit, "1111111bd2be8b8578b46ab09baf2c8731376de0");
    assert_eq!(marker.content, Some(fixture.id(&entry("jira")).unwrap()));
    assert_eq!(fixture.json(INDEX)["plugins"][1]["version"], "2.0.0");
    assert_eq!(names_in(&store), ONLY);

    let said = replace_as(&fixture, &entry("other"), "other", &move_folder).unwrap_err();
    assert_eq!(said, "other is not installed");
    assert_eq!(fixture.installed(), ["anc", "jira"]);
    assert_eq!(names_in(&store), ONLY);
}

#[test]
fn a_replace_that_fails_changes_nothing() {
    let fails = |fixture: &Fixture, entry: &Entry, move_to: Move, why: &str| {
        let store = fixture.store();
        let before = bytes_in(&store);
        let said = replace_as(fixture, entry, "jira", move_to).unwrap_err();
        assert!(said.contains(why), "{said}");
        assert_eq!(bytes_in(&store), before, "{why}");
        assert_eq!(fixture.installed(), ["jira"]);
        assert_eq!(names_in(&store), ONLY);
    };
    let jira = entry("jira");

    // A file where a skill's folder is to be.
    let clash = with_a_newer_one();
    clash.write("skills/b", "");
    clash.write("more/b/SKILL.md", "");
    let mut more = entry("jira");
    more.overrides.insert("skills".into(), json!("./more"));
    fails(&clash, &more, &move_folder, "cannot write skills/b");

    let fixture = with_a_newer_one();
    // Fails the move of what `is_it` says, and does the others.
    let but = |is_it: &dyn Fn(&Path, &Path) -> bool, from: &Path, to: &Path| match is_it(from, to) {
        true => Err(io::Error::other("no")),
        false => move_folder(from, to),
    };
    let is = |path: &Path, start: &str| {
        let name = path.file_name().unwrap().to_str().unwrap();
        name.starts_with(start)
    };
    let away = |from: &Path, to: &Path| but(&|_, to| is(to, OLD), from, to);
    fails(&fixture, &jira, &away, "cannot move the old jira away: no");
    let there = |from: &Path, to: &Path| but(&|from, to| is(from, TMP) && is(to, "jira"), from, to);
    fails(&fixture, &jira, &there, "cannot put jira in the store: no");

    let index = fixture.store().join(INDEX);
    fs::remove_file(&index).unwrap();
    write(&index, "x", "");
    let before = bytes_in(&fixture.store());
    let said = replace_as(&fixture, &jira, "jira", &move_folder).unwrap_err();
    assert!(said.contains("index"), "{said}");
    assert_eq!(bytes_in(&fixture.store()), before);
    assert_eq!(names_in(&fixture.store()), ONLY);
}

#[test]
fn a_plugin_in_use() {
    use std::cell::Cell;

    use super::super::service::patiently;
    use hub_platform::HostOs::Windows;

    let fixture = with_a_newer_one();
    let store = fixture.store();
    let before = bytes_in(&store);
    let tries = Cell::new(0);
    let refusing = |times: u32, e: &dyn Fn() -> io::Error, from: &Path, to: &Path| {
        patiently(|| {
            let is_old = to.starts_with(store.join(".old-jira"));
            if is_old && tries.replace(tries.get() + 1) < times {
                return Err(e());
            }
            hub_platform::rename_no_replace(from, to)
        })
    };
    let denied = || io::Error::from(ErrorKind::PermissionDenied);
    // `ERROR_SHARING_VIOLATION`; another error on Linux.
    let sharing = || io::Error::from_raw_os_error(32);
    let is_windows = hub_platform::host_os() == Windows;
    let errors: [&dyn Fn() -> io::Error; 2] = [&denied, &sharing];
    for e in errors {
        tries.set(0);
        let always = |from: &Path, to: &Path| refusing(u32::MAX, e, from, to);
        let said = replace_as(&fixture, &entry("jira"), "jira", &always).unwrap_err();
        assert_eq!(said == "in use", is_windows, "{said}");
        assert!(!is_windows || tries.get() > 3);
        assert_eq!(bytes_in(&store), before);
    }

    tries.set(0);
    let twice = |from: &Path, to: &Path| refusing(2, &denied, from, to);
    replace_as(&fixture, &entry("jira"), "jira", &twice).unwrap();
    assert_eq!(tries.get(), 3);
    assert!(fixture.packed("jira").contains(&"new.md".to_string()));
}

#[test]
fn an_interrupted_replace_is_put_right() {
    let fixture = Fixture::new(&["skills/a/SKILL.md"]);
    let store = fixture.store();
    put_right(&store);
    assert!(!store.exists());

    fixture.pack("jira").unwrap();
    fixture.pack("anc").unwrap();
    let whole = bytes_in(&store);
    fs::rename(store.join("plugins/jira"), store.join(".old-jira")).unwrap();
    write(&store, ".old-ANC/skills/a/SKILL.md", "old");
    write(&store, ".tmp-1/x", "");
    put_right(&store);
    sweep(&store);
    rebuild_index(&store, MARKET).unwrap();
    assert_eq!(bytes_in(&store), whole);
    assert_eq!(names_in(&store), ONLY);
}
