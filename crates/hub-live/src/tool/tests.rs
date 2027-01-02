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
    let set = |starts_on: bool, agents: &[(&str, bool)], projects: &[(&str, &str, bool)]| {
        let mut switches = ServiceSwitches::starting(starts_on);
        for (agent, on) in agents {
            switches.agents.insert(agent.to_string(), *on);
        }
        for (project, kind, on) in projects {
            let kinds = switches.projects.entry(project.to_string()).or_default();
            kinds.insert(kind.to_string(), *on);
        }
        switches
    };
    let here = place("a", "claude", Some("p"));
    let nowhere = place("a", "claude", None);
    for starts_on in [true, false] {
        for turned in [true, false] {
            let agent = [("a", turned)];
            let of_another = [("p", "codex", turned), ("q", "claude", turned)];
            for (agents, projects, expected) in [
                (&[][..], &[][..], starts_on),
                (&agent, &[], turned),
                (&[("b", turned)], &[], starts_on),
                (&agent, &[("p", "claude", !turned)], !turned),
                (&[], &[("p", "claude", turned)], turned),
                (&[], &of_another, starts_on),
                (&agent, &[("p", "codex", !turned)], turned),
            ] {
                let switches = set(starts_on, agents, projects);
                assert_eq!(switches.is_on(&here), expected, "{switches:?}");
            }
            let of_project = [("p", "claude", !turned)];
            assert_eq!(set(starts_on, &[], &of_project).is_on(&nowhere), starts_on);
            assert_eq!(set(starts_on, &agent, &of_project).is_on(&nowhere), turned);
        }
    }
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

    let empty = json!({ "startsOn": true, "agents": {}, "projects": {} });
    let some = json!({
        "startsOn": false,
        "agents": { "01AGENT": true, "01OTHER": false },
        "projects": { "d:\\work\\.git": { "claude": false, "codex": true } },
    });
    for text in [empty, some] {
        let switches: ServiceSwitches = serde_json::from_value(text.clone()).unwrap();
        assert_eq!(serde_json::to_value(&switches).unwrap(), text);
    }
}
