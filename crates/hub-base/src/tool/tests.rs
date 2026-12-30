use serde_json::json;

use super::*;

fn place(agent: &str, kind: &str, project: Option<&str>) -> Place {
    Place {
        agent: agent.to_string(),
        kind: kind.to_string(),
        project: project.map(str::to_string),
    }
}

#[test]
fn the_project_goes_first() {
    let set = |off: &[&str], projects: &[(&str, &str, bool)]| {
        let mut switches = ServiceSwitches {
            off: off.iter().map(|agent| agent.to_string()).collect(),
            ..ServiceSwitches::default()
        };
        for (project, kind, on) in projects {
            let kinds = switches.projects.entry(project.to_string()).or_default();
            kinds.insert(kind.to_string(), *on);
        }
        switches
    };
    let here = place("a", "claude", Some("p"));
    let on = [("p", "claude", true)];
    let off = [("p", "claude", false)];
    let of_another = [("p", "codex", false), ("q", "claude", false)];
    for (switches, expected) in [
        (set(&[], &[]), true),
        (set(&["a"], &[]), false),
        (set(&["b"], &[]), true),
        (set(&["a"], &on), true),
        (set(&[], &off), false),
        (set(&[], &of_another), true),
        (set(&["a"], &[("p", "codex", true)]), false),
    ] {
        assert_eq!(switches.is_on(&here), expected, "{switches:?}");
    }
    let nowhere = place("a", "claude", None);
    assert!(set(&[], &off).is_on(&nowhere));
    assert!(!set(&["a"], &on).is_on(&nowhere));
}

#[test]
fn switches_as_json() {
    let known = place("01AGENT", "codex", Some("d:\\work\\.git"));
    let unknown = place("01AGENT", "codex", None);
    for (place, project) in [(known, json!("d:\\work\\.git")), (unknown, json!(null))] {
        let text = json!({ "agent": "01AGENT", "kind": "codex", "project": project });
        assert_eq!(serde_json::to_value(&place).unwrap(), text);
        assert_eq!(serde_json::from_value::<Place>(text).unwrap(), place);
    }

    let empty = json!({ "off": [], "projects": {} });
    let some = json!({
        "off": ["01AGENT", "01OTHER"],
        "projects": { "d:\\work\\.git": { "claude": false, "codex": true } },
    });
    for text in [empty, some] {
        let switches: ServiceSwitches = serde_json::from_value(text.clone()).unwrap();
        assert_eq!(serde_json::to_value(&switches).unwrap(), text);
    }
}
