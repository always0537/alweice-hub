use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::testing::alone::Alone;

pub(super) fn agent(alone: &Alone, kind: &str, name: &str) -> (String, PathBuf) {
    let dir = alone.folder(name);
    let file = match kind {
        "claude" => "settings.json",
        _ => "config.toml",
    };
    (alone.add_agent(kind, Some(&dir), name).id, dir.join(file))
}

pub(super) fn store(alone: &Alone, name: &str, agent: Option<&str>, value: &str) {
    let sql = "INSERT INTO agent_variables (name, agent_id, value) VALUES (?1, ?2, ?3)
               ON CONFLICT (name, ifnull(agent_id, '')) DO UPDATE SET value = excluded.value";
    alone.conn().execute(sql, (name, agent, value)).unwrap();
}

fn variables_in(path: &Path) -> BTreeMap<String, String> {
    let Ok(text) = fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    if path.ends_with("settings.json") {
        let settings: Value = serde_json::from_str(&text).unwrap();
        let env = settings["env"].as_object().cloned().unwrap_or_default();
        let text = |v: Value| v.as_str().unwrap().to_string();
        return env.into_iter().map(|(k, v)| (k, text(v))).collect();
    }
    let table = text.split("[shell_environment_policy.set]").nth(1);
    let lines = table.unwrap_or_default().lines().skip(1);
    lines
        .take_while(|line| !line.starts_with('['))
        .filter_map(|line| line.split_once(" = "))
        .map(|(k, v)| (k.to_string(), v.trim_matches('"').to_string()))
        .collect()
}

pub(super) fn assert_has(path: &Path, want: &[(&str, &str)]) {
    let want = want.iter().map(|(k, v)| (k.to_string(), v.to_string()));
    assert_eq!(variables_in(path), want.collect(), "{}", path.display());
}
