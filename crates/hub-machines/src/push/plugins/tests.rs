use super::*;

fn updated(plugins: Value) -> Value {
    json!({ "id": "01K", "event": "updated", "plugins": plugins })
}

fn failed(problems: Value) -> Value {
    json!({ "id": "01K", "event": "failed", "problems": problems })
}

/// A notice of one update that failed because of `why`.
fn not_updated(why: Value) -> Value {
    failed(json!([{ "kind": "update", "name": "qadb", "why": why }]))
}

fn jira() -> Value {
    json!({ "name": "jira", "version": "1.0.0", "off": [] })
}

fn in_use() -> Value {
    json!({ "code": "IN_USE", "message": "It is in use." })
}

fn pushed_from(data: &Value, machine: Option<(&str, &str)>) -> Value {
    let (body, _) = PluginNotice::read(data).unwrap().push(machine);
    assert!(body.len() <= MAX_PAYLOAD, "{} bytes", body.len());
    serde_json::from_slice(&body).unwrap()
}

fn pushed(data: &Value) -> Value {
    pushed_from(data, None)
}

#[test]
fn says_what_the_plugins_said() {
    let plugins = json!([{ "name": "dev-team", "version": "3.7.0", "off": [] },
                         { "name": "qadb", "version": null, "off": ["Codex"] }]);
    assert_eq!(
        pushed(&updated(plugins.clone())),
        json!({ "v": 1, "kind": "plugins", "id": "01K", "event": "updated",
                "plugins": plugins, "more": 0 })
    );

    let cant_install = json!({ "code": "CANT_INSTALL", "message": "No.",
                               "blocked": "extras", "extras": ["hooks"] });
    let agents_failed = json!({ "code": "AGENTS_FAILED", "message": "Couldn't change Codex",
                                "failures": [{ "agent": "Codex", "message": "no" }] });
    for (kind, why) in [
        ("update", in_use()),
        ("check", in_use()),
        ("update", cant_install),
        ("update", agents_failed),
        // Kept somewhere the Hub does not download from.
        ("check", json!({ "code": "CANT_INSTALL", "message": "No." })),
    ] {
        let problems = json!([{ "kind": kind, "name": "qadb", "why": why }]);
        assert_eq!(
            pushed(&failed(problems.clone())),
            json!({ "v": 1, "kind": "plugins", "id": "01K", "event": "failed",
                    "problems": problems, "more": 0 })
        );
    }
}

#[test]
fn several_problems_have_no_reasons() {
    let data = failed(json!([
        { "kind": "update", "name": "qadb", "why": in_use() },
        { "kind": "check", "name": "team", "why": in_use() },
    ]));
    assert_eq!(
        pushed(&data)["problems"],
        json!([{ "kind": "update", "name": "qadb" }, { "kind": "check", "name": "team" }])
    );
}

#[test]
fn long_ones_are_cut() {
    // Two bytes each: it is characters that count.
    let (long, name) = ("é".repeat(65), "é".repeat(64));
    let (long_reason, reason) = ("é".repeat(201), "é".repeat(200));
    let (six, five) = (vec![&long; 6], vec![&name; 5]);

    let data = updated(json!([{ "name": long, "version": long, "off": six }]));
    let said = pushed_from(&data, Some(("m1", &long)));
    assert_eq!(
        said["plugins"],
        json!([{ "name": name, "version": name, "off": five }])
    );
    assert_eq!(said["machine"]["name"], json!(name));

    let why = json!({ "code": "CANT_INSTALL", "message": long_reason,
                      "blocked": "extras", "extras": six });
    let data = failed(json!([{ "kind": "update", "name": long, "why": why }]));
    let why = json!({ "code": "CANT_INSTALL", "message": reason,
                      "blocked": "extras", "extras": five });
    assert_eq!(
        pushed(&data)["problems"],
        json!([{ "kind": "update", "name": name, "why": why }])
    );

    let failures = |agent: &str, message: &str, count| {
        let failure = json!({ "agent": agent, "message": message });
        let failures = vec![failure; count];
        json!({ "code": "AGENTS_FAILED", "message": "No.", "failures": failures })
    };
    // Six with long reasons would not fit, which is another rule.
    for (sent, expected) in [
        (failures("Codex", "no", 6), failures("Codex", "no", 5)),
        (
            failures(&long, &long_reason, 1),
            failures(&name, &reason, 1),
        ),
    ] {
        assert_eq!(pushed(&not_updated(sent))["problems"][0]["why"], expected);
    }
}

#[test]
fn it_always_fits() {
    let plugins: Vec<Value> = (0..200)
        .map(|n| json!({ "name": format!("plugin-{n}"), "version": "1.0.0", "off": [] }))
        .collect();
    let said = pushed(&updated(json!(plugins)));
    let kept = said["plugins"].as_array().unwrap();
    assert!(!kept.is_empty());
    assert_eq!(kept[..], plugins[..kept.len()]);
    assert_eq!(said["more"], json!(200 - kept.len()));
    let next = plugins[kept.len()].to_string();
    let with_next = said.to_string().len() + ",".len() + next.len();
    assert!(with_next > MAX_PAYLOAD, "one more would have fit");

    let long = "😀".repeat(200);
    let failures = ["A", "B", "C", "D", "E"].map(|a| json!({ "agent": a, "message": long }));
    let why = json!({ "code": "AGENTS_FAILED", "message": long, "failures": failures });
    let said = pushed(&not_updated(why));
    assert_eq!(said["more"], 0);
    let kept = said["problems"][0]["why"]["failures"].as_array().unwrap();
    assert!(!kept.is_empty() && kept.len() < failures.len());
    assert_eq!(kept[..], failures[..kept.len()]);

    // The most there can be: JSON takes six bytes for each of these characters.
    let (name, reason) = ("\u{1}".repeat(64), "\u{1}".repeat(200));
    let from = |mut data: Value| {
        data["id"] = json!(name);
        pushed_from(&data, Some(("01JZZZZZZZZZZZZZZZZZZZZZZZ", &name)))
    };
    let plugin = json!({ "name": name, "version": name, "off": vec![&name; 5] });
    let said = from(updated(json!([plugin])));
    assert_eq!(said["plugins"][0]["version"], json!(name));
    assert_eq!(said["plugins"][0]["off"][0], json!(name));

    let failure = json!({ "agent": name, "message": reason });
    let agents_failed = json!({ "code": "AGENTS_FAILED", "message": reason,
                                "failures": vec![failure; 5] });
    let cant_install = json!({ "code": "CANT_INSTALL", "message": reason,
                               "blocked": name, "extras": vec![&name; 5] });
    for (why, details) in [(agents_failed, "failures"), (cant_install, "extras")] {
        let problem = json!({ "kind": "update", "name": name, "why": why });
        let said = from(failed(json!([problem])));
        let why = &said["problems"][0]["why"];
        assert_eq!(why[details].as_array().unwrap().len(), 1, "{details}");
        assert!(!why["message"].as_str().unwrap().is_empty(), "{details}");
    }
}

#[test]
fn names_the_machine() {
    let said = pushed_from(&updated(json!([jira()])), Some(("m1", "dev-box")));
    assert_eq!(said["machine"], json!({ "id": "m1", "name": "dev-box" }));
}

#[test]
fn what_makes_no_sense_is_dropped() {
    let id = |id: Value| json!({ "id": id, "event": "updated", "plugins": [jira()] });
    // After one that is fine: every one is read.
    let plugin = |plugin: Value| updated(json!([jira(), plugin]));
    let off = |off: Value| plugin(json!({ "name": "a", "version": null, "off": off }));
    let problem = |kind: &str, why: Value| {
        failed(json!([
            { "kind": "check", "name": "team", "why": in_use() },
            { "kind": kind, "name": "qadb", "why": why },
        ]))
    };
    let cant_install = |blocked: Value, extras: Value| {
        let why =
            json!({ "code": "CANT_INSTALL", "message": "", "blocked": blocked, "extras": extras });
        problem("update", why)
    };
    let agents_failed = |failures: Value| {
        let why = json!({ "code": "AGENTS_FAILED", "message": "", "failures": failures });
        problem("update", why)
    };
    for data in [
        id(json!("x".repeat(64))),
        off(json!(["B"])),
        problem("update", in_use()),
        cant_install(json!("settings"), json!([])),
        agents_failed(json!([{ "agent": "Codex", "message": "no" }])),
    ] {
        assert!(PluginNotice::read(&data).is_some(), "{data}");
    }
    for data in [
        Value::Null,
        json!("updated"),
        json!(["01K", "updated", [jira()]]),
        json!({ "event": "updated", "plugins": [jira()] }),
        id(json!(7)),
        id(json!("x".repeat(65))),
        json!({ "id": "01K", "plugins": [jira()] }),
        json!({ "id": "01K", "event": "removed", "plugins": [jira()] }),
        json!({ "id": "01K", "event": "failed", "plugins": [jira()] }),
        updated(json!([])),
        updated(json!({ "jira": "1.0.0" })),
        failed(json!([])),
        plugin(json!("a")),
        plugin(json!({ "name": 7, "version": null, "off": [] })),
        plugin(json!({ "name": "a", "version": 7, "off": [] })),
        off(json!("B")),
        // The last one would not be said.
        off(json!(["B", "B", "B", "B", "B", 7])),
        failed(json!([{ "kind": "check", "name": 7, "why": in_use() }])),
        problem("remove", in_use()),
        problem("check", json!("It is in use.")),
        problem("check", json!({ "code": "IN_USE", "message": 7 })),
        problem("check", json!({ "code": "X".repeat(65), "message": "" })),
        cant_install(json!(7), json!([])),
        cant_install(json!("extras"), json!([7])),
        agents_failed(json!([])),
        agents_failed(json!([{ "agent": 7, "message": "no" }])),
        agents_failed(json!([{ "agent": "Codex", "message": 7 }])),
    ] {
        assert_eq!(PluginNotice::read(&data), None, "{data}");
    }
}

#[test]
fn more_fields_do_no_harm() {
    let mut data = updated(json!([jira()]));
    let expected = pushed(&data);
    data["later"] = json!("x");
    data["machine"] = json!({ "id": "m9", "name": "not this" });
    data["plugins"][0]["later"] = json!({ "x": 1 });
    assert_eq!(pushed(&data), expected);

    let failures = json!([{ "agent": "Codex", "message": "no" }]);
    let why = json!({ "code": "AGENTS_FAILED", "message": "No.", "failures": failures });
    let mut data = not_updated(why);
    let expected = pushed(&data);
    let problem = &mut data["problems"][0];
    problem["later"] = json!(1);
    problem["why"]["later"] = json!(1);
    problem["why"]["failures"][0]["later"] = json!(1);
    assert_eq!(pushed(&data), expected);
}
