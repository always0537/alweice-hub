use std::fs;

use hub_agent_base::plugins::MARKER_FILE;
use serde_json::{Value, json};

use crate::alone::{Alone, url_of};
use crate::testing::{SKILL, offering, row, write};

#[tokio::test]
async fn a_commit_is_looked_into_once() {
    let alone = Alone::start_with(&[], |_| {}).await;
    let id = alone.add_jira("qa").await;
    let skills = async || row(&alone.list().await, "jira")["skills"].clone();
    assert_eq!(skills().await, 1);
    let folder = alone.inner().marketplaces().join(&id);
    write(&folder, "jira/skills/b/SKILL.md", SKILL);
    assert_eq!(skills().await, 1);

    for name in ["b", "c"] {
        let file = (&*format!("jira/skills/{name}/SKILL.md"), SKILL);
        alone.git.commit(&url_of("qa"), &[file]);
    }
    assert_eq!(alone.refresh(&id).await, None);
    assert_eq!(skills().await, 3);
    alone.plugins.shutdown().await;
}

async fn with_installed(names: [&str; 2], more: &[(&str, &str)]) -> (Alone, String) {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let files = names.map(|name| format!("{name}/skills/a/SKILL.md"));
    let files = files.iter().map(|path| (&**path, SKILL));
    let files: Vec<(&str, &str)> = files.chain(more.iter().copied()).collect();
    let id = alone.add("qa", &offering("qa", &names), &files).await;
    for name in names {
        assert_eq!(alone.take(&id, name).await, None, "{name}");
    }
    (alone, id)
}

async fn updates(alone: &Alone, names: [&str; 2]) -> [Value; 2] {
    let listed = alone.list().await;
    names.map(|name| row(&listed, name)["update"].clone())
}

fn newer(version: Value) -> Value {
    json!({ "version": version, "blocked": null, "extras": [], "addsMcpServers": 0 })
}

const NOTHING: [Value; 2] = [Value::Null, Value::Null];

#[tokio::test]
async fn looks_only_once() {
    let names = ["same", "other"];
    let (alone, id) = with_installed(names, &[]).await;
    alone.git.commit(&url_of("qa"), &[("other/x.md", "x")]);
    assert_eq!(alone.refresh(&id).await, None);
    let first = updates(&alone, names).await;
    assert_eq!(first, [Value::Null, newer(Value::Null)]);
    let folder = alone.inner().marketplaces().join(&id);
    write(&folder, "same/x.md", "x");
    fs::remove_file(folder.join("other/x.md")).unwrap();
    assert_eq!(updates(&alone, names).await, first);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn files_left_in_the_store_are_no_update() {
    let names = ["jira", "wiki"];
    let (mut alone, _) = with_installed(names, &[]).await;
    let folder = alone.inner().store().join("plugins/jira");
    write(&folder, "skills/a/__pycache__/x.pyc", "x");
    write(&folder, "skills/a/SKILL.md", "Changed");
    assert_eq!(updates(&alone, names).await, NOTHING);
    alone.restart().await;
    assert_eq!(updates(&alone, names).await, NOTHING);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_plugin_packed_before_there_were_ids() {
    let names = ["bare", "versioned"];
    let manifest = (
        "versioned/.claude-plugin/plugin.json",
        r#"{"version":"1.0.0"}"#,
    );
    let (alone, id) = with_installed(names, &[manifest]).await;
    let markers = names.map(|name| {
        let folder = alone.inner().store().join("plugins").join(name);
        let path = folder.join(MARKER_FILE);
        let mut marker: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        marker.as_object_mut().unwrap().remove("content").unwrap();
        let text = marker.to_string();
        fs::write(&path, &text).unwrap();
        (path, text)
    });
    assert_eq!(updates(&alone, names).await, NOTHING);
    alone.git.commit(&url_of("qa"), &[("README.md", "x")]);
    assert_eq!(alone.refresh(&id).await, None);
    assert_eq!(alone.git.downloads(&url_of("qa")), 2);
    assert_eq!(updates(&alone, names).await, NOTHING);
    let changed = names.map(|name| format!("{name}/skills/a/SKILL.md"));
    let changed = changed.each_ref().map(|path| (&**path, "Another"));
    alone.git.commit(&url_of("qa"), &changed);
    assert_eq!(alone.refresh(&id).await, None);
    let expected = [newer(Value::Null), newer(json!("1.0.0"))];
    assert_eq!(updates(&alone, names).await, expected);
    for (path, text) in markers {
        assert_eq!(fs::read_to_string(path).unwrap(), text);
    }
    alone.plugins.shutdown().await;
}
