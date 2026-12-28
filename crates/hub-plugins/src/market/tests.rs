use serde_json::json;

use super::super::folder::tests::{link, write};
use super::*;

const SHA: &str = "2de00883bd2be8b8578b46ab09baf2c8731376de";

fn read(json: &Value) -> Result<Marketplace, MarketError> {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), FILE, json.to_string());
    read_marketplace(dir.path())
}

/// The source of the only entry of a marketplace.
fn source_of(source: Value) -> Source {
    let json = json!({"name": "qa", "plugins": [{"name": "x", "source": source}]});
    read(&json).unwrap().plugins.remove(0).source
}

fn git(url: &str, path: Option<&str>, rev: Option<Rev>) -> Source {
    Source::Git {
        url: url.into(),
        path: path.map(Into::into),
        rev,
    }
}

#[test]
fn reads_every_source() {
    let market = read(&json!({
        "name": "qa",
        "owner": {"name": "QA"},
        "metadata": {"pluginRoot": "./plugins"},
        "plugins": [
            {"name":"agent-sdk-dev","source":"./plugins/agent-sdk-dev"},
            {"name":"ai-plugins","source":{"source":"url","url":"https://github.com/endorlabs/ai-plugins.git","sha":"2de00883bd2be8b8578b46ab09baf2c8731376de"}},
            {"name":"42crunch-api-security-testing","source":{"source":"git-subdir","url":"https://github.com/42Crunch-AI/claude-plugins.git","path":"plugins/api-security-testing","ref":"v1.5.5","sha":"faf5305385de8afed9468904e8639be737aff39e"}},
            {"name":"formatter","source":{"source":"github","repo":"your-org/formatter","ref":"v2.0.0","sha":"a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0"}},
            {"name":"formatter-2","source":"formatter"},
            {"name":"xcode","source":{"source":"command","command":"xcrun agent plugin path --plugin-format claude","mode":"link"}},
            {
                "name": "whole", "source": "./", "version": "1.2", "description": "All of it",
                "category": "x", "strict": false,
                "skills": ["./skills/a"], "commands": "./c", "hooks": {}, "mcpServers": null,
                "experimental": {"themes": "./t"}
            },
        ],
    }))
    .unwrap();
    assert_eq!(market.name, "qa");
    let sources: Vec<(&str, Source)> = market
        .plugins
        .iter()
        .map(|entry| (entry.name.as_str(), entry.source.clone()))
        .collect();
    let sha = |sha: &str| Some(Rev::Sha(sha.into()));
    assert_eq!(
        sources,
        [
            (
                "agent-sdk-dev",
                Source::Path("plugins/agent-sdk-dev".into())
            ),
            (
                "ai-plugins",
                git(
                    "https://github.com/endorlabs/ai-plugins.git",
                    None,
                    sha(SHA)
                )
            ),
            (
                "42crunch-api-security-testing",
                git(
                    "https://github.com/42Crunch-AI/claude-plugins.git",
                    Some("plugins/api-security-testing"),
                    sha("faf5305385de8afed9468904e8639be737aff39e")
                )
            ),
            (
                "formatter",
                git(
                    "https://github.com/your-org/formatter.git",
                    None,
                    sha("a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0")
                )
            ),
            ("formatter-2", Source::Path("plugins/formatter".into())),
            ("xcode", Source::Unsupported),
            ("whole", Source::Path(String::new())),
        ]
    );
    let first = &market.plugins[0];
    assert_eq!((&first.version, &first.description), (&None, &None));
    assert!(first.overrides.is_empty());
    let whole = market.plugins.last().unwrap();
    assert_eq!(whole.version.as_deref(), Some("1.2"));
    assert_eq!(whole.description.as_deref(), Some("All of it"));
    assert_eq!(
        Value::Object(whole.overrides.clone()),
        json!({"skills": ["./skills/a"], "commands": "./c", "hooks": {}, "mcpServers": null, "experimental": {"themes": "./t"}})
    );
}

#[test]
fn a_marketplace_that_cannot_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let missing = Err(MarketError::Missing);
    assert_eq!(read_marketplace(dir.path()), missing);
    assert_eq!(read_marketplace(&dir.path().join("nothing")), missing);

    for (text, why) in [
        ("{", "not valid JSON"),
        ("[]", "no name"),
        (r#"{"plugins":[]}"#, "no name"),
        (r#"{"name":"../x","plugins":[]}"#, "name is not allowed"),
        (r#"{"name":"qa"}"#, "no list of plugins"),
        (r#"{"name":"qa","plugins":{}}"#, "no list of plugins"),
    ] {
        write(dir.path(), FILE, text);
        match read_marketplace(dir.path()) {
            Err(MarketError::Invalid(said)) => assert!(said.contains(why), "{text}: {said}"),
            other => panic!("{text}: {other:?}"),
        }
    }
}

#[test]
fn a_marketplace_file_that_links_out_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "out.json", r#"{"name":"qa","plugins":[]}"#);
    let root = dir.path().join("repo");
    if !link(&dir.path().join("out.json"), &root.join(FILE)) {
        return;
    }
    let read = read_marketplace(&root);
    assert!(matches!(read, Err(MarketError::Invalid(_))), "{read:?}");
}

#[test]
fn names_are_checked() {
    let long = "x".repeat(65);
    let bad = [
        "../x", "a/b", "con", "nul.txt", "x.", &long, "", ".x", "-x", "é",
    ];
    let good = ["a", "A.b_c-1", "console", &long[1..]];
    let entry = |name: &&str| json!({"name": name, "source": "./x"});
    let mut plugins: Vec<Value> = bad.iter().map(entry).collect();
    plugins.extend(good.iter().map(entry));
    plugins.extend([
        json!({"name": "Jira", "source": "./first"}),
        json!({"name": "jira", "source": "./second"}),
        json!({"source": "./x"}),
        json!("x"),
    ]);
    let market = read(&json!({"name": "qa", "plugins": plugins})).unwrap();
    let mut expected: Vec<(&str, Source)> = Vec::new();
    expected.extend(bad.map(|name| (name, Source::Unsupported)));
    expected.extend(good.map(|name| (name, Source::Path("x".into()))));
    expected.push(("Jira", Source::Path("first".into())));
    let found: Vec<(&str, Source)> = market
        .plugins
        .iter()
        .map(|entry| (entry.name.as_str(), entry.source.clone()))
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn sources_are_checked() {
    let with_root = |root: &str, source: &str| {
        let json = json!({
            "name": "qa",
            "metadata": {"pluginRoot": root},
            "plugins": [{"name": "x", "source": source}],
        });
        read(&json).unwrap().plugins.remove(0).source
    };
    let path = |path: &str| Source::Path(path.into());
    assert_eq!(with_root("./plugins", "x"), path("plugins/x"));
    assert_eq!(with_root("plugins/", "x"), path("plugins/x"));
    assert_eq!(with_root("./plugins", "./x"), path("x"));
    assert_eq!(with_root("./plugins", "."), path(""));
    for (root, source) in [("./plugins", "a/b"), ("./plugins", ".."), ("../out", "x")] {
        assert_eq!(with_root(root, source), Source::Unsupported, "{source}");
    }
    assert_eq!(source_of(json!("./not/there")), path("not/there"));

    let url = "https://github.com/o/r.git";
    let secret = "https://u:p@github.com/o/r.git";
    for source in [
        json!("../out"),
        json!("./../out"),
        json!("./a/../../out"),
        json!(r"./a\..\..\out"),
        json!("/etc"),
        json!("C:/x"),
        json!("./C:/x"),
        json!("x"),
        json!(null),
        json!({"source": "url"}),
        json!({"source": "url", "url": secret}),
        json!({"source": "url", "url": "http://github.com/o/r"}),
        json!({"source": "url", "url": url, "ref": "--upload-pack=x"}),
        json!({"source": "url", "url": url, "ref": "-x"}),
        json!({"source": "url", "url": url, "ref": "a..b"}),
        json!({"source": "url", "url": url, "ref": ""}),
        json!({"source": "url", "url": url, "ref": 1}),
        json!({"source": "url", "url": url, "sha": &SHA[1..]}),
        json!({"source": "url", "url": url, "sha": format!("{}g", &SHA[1..])}),
        json!({"source": "github", "repo": "https://github.com/o/r"}),
        json!({"source": "github", "repo": "o"}),
        json!({"source": "git-subdir", "url": url}),
        json!({"source": "git-subdir", "url": url, "path": "../out"}),
        json!({"source": "git-subdir", "url": url, "path": "/etc"}),
        json!({"source": "npm", "package": "@o/x"}),
    ] {
        assert_eq!(source_of(source.clone()), Source::Unsupported, "{source}");
    }

    let long = "AB".repeat(32);
    assert_eq!(
        source_of(json!({"source": "url", "url": url, "sha": long})),
        git(url, None, Some(Rev::Sha(long.to_lowercase())))
    );
    assert_eq!(
        source_of(json!({"source": "git-subdir", "url": "o/r", "path": "./", "ref": "f/x-1"})),
        git(url, None, Some(Rev::Ref("f/x-1".into())))
    );
    assert_eq!(
        source_of(json!({"source": "github", "repo": "o/r"})),
        git(url, None, None)
    );
}
