use super::*;

const METADATA: &str = include_str!("../../testdata/cargo-metadata.json");

const PARTS_METADATA: &str = include_str!("../../testdata/cargo-metadata-parts.json");

fn workspace() -> Workspace {
    Workspace::parse(METADATA, "/repo").unwrap()
}

fn parts_workspace() -> Workspace {
    Workspace::parse(PARTS_METADATA, "/repo").unwrap()
}

fn select(
    changed: &[String],
    workspace: &Workspace,
    changed_tags: &ChangedTags,
    base_label: &str,
    exists: impl Fn(&str) -> bool,
) -> Selection {
    super::select(
        changed,
        workspace,
        changed_tags,
        &ChangedSettings::new(),
        base_label,
        exists,
    )
}

fn select_with(changed: &[&str], exists: impl Fn(&str) -> bool) -> Selection {
    let changed: Vec<String> = changed.iter().map(|p| p.to_string()).collect();
    select(
        &changed,
        &workspace(),
        &ChangedTags::new(),
        "HEAD^1",
        exists,
    )
}

fn selected(changed: &[&str]) -> Selection {
    select_with(changed, |_| true)
}

fn crates(names: &[&str]) -> Rust {
    Rust::Crates(names.iter().map(|n| (n.to_string(), Pick::All)).collect())
}

fn files(paths: &[&str]) -> Vitest {
    Vitest::Files(paths.iter().map(|p| p.to_string()).collect())
}

fn parts(s: Selection) -> (Rust, Vitest, bool, bool, bool) {
    (s.rust, s.vitest, s.e2e, s.real_os, s.all)
}

#[test]
fn classifies_each_kind_of_path() {
    let none = || Rust::None;
    for (path, expected) in [
        (
            "web/e2e/a.spec.ts",
            (none(), Vitest::None, true, false, false),
        ),
        (
            "web/package-lock.json",
            (none(), Vitest::All, true, false, false),
        ),
        (
            "web/vite.config.ts",
            (none(), Vitest::All, true, false, false),
        ),
        (
            "web/vite.sw.config.ts",
            (none(), Vitest::All, true, false, false),
        ),
        (
            "web/vitest.config.ts",
            (none(), Vitest::All, true, false, false),
        ),
        (
            "web/tsconfig.json",
            (none(), Vitest::All, true, false, false),
        ),
        ("web/index.html", (none(), Vitest::All, true, false, false)),
        (
            "web/public/x.png",
            (none(), Vitest::All, true, false, false),
        ),
        ("web/src/a/b.css", (none(), Vitest::All, true, false, false)),
        (
            "web/src/api.ts",
            (none(), files(&["src/api.ts"]), true, false, false),
        ),
        (
            "web/README.md",
            (none(), files(&["README.md"]), true, false, false),
        ),
        (
            "crates/hub-cli/src/main.rs",
            (crates(&["hub-cli"]), Vitest::None, true, true, false),
        ),
        (
            "crates/hub-cli/notes.md",
            (crates(&["hub-cli"]), Vitest::None, true, true, false),
        ),
        ("docs/proxy.md", (none(), Vitest::None, false, false, false)),
        (
            "prd/a/picture.png",
            (none(), Vitest::None, false, false, false),
        ),
        ("CLAUDE.md", (none(), Vitest::None, false, false, false)),
        (
            "README.md",
            (crates(&["xtask"]), Vitest::None, false, false, false),
        ),
    ] {
        assert_eq!(parts(selected(&[path])), expected, "{path}");
    }
    assert_eq!(
        parts(select_with(&["web/src/api.ts"], |_| false)),
        (none(), Vitest::All, true, false, false),
        "a deleted web file"
    );
    for path in [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        ".cargo/config.toml",
        ".config/nextest.toml",
        ".github/workflows/ci.yml",
        "xtask/src/ci.rs",
        "scripts/install.sh.in",
        ".gitignore",
        "crates/not-a-package/x.rs",
    ] {
        assert_eq!(
            parts(selected(&[path])),
            (Rust::All, Vitest::All, true, true, true),
            "{path}"
        );
    }
}

#[test]
fn selects_the_crates_that_depend_on_it() {
    for (path, expected) in [
        (
            "crates/hub-platform/src/lib.rs",
            &["hub-agent", "hub-platform", "hub-ssh", "xtask"][..],
        ),
        ("crates/hub-cli/src/main.rs", &["hub-cli"]),
        ("crates/hub-agent/src/lib.rs", &["hub-agent", "xtask"]),
        (
            "crates/hub-client/src/lib.rs",
            &["hub-client", "hub-ssh", "xtask"],
        ),
    ] {
        assert_eq!(selected(&[path]).rust, crates(expected), "{path}");
    }
    assert_eq!(
        Vec::from_iter(workspace().with_dependents(&BTreeSet::from(["hub-client".to_string()]))),
        ["hub-cli", "hub-client", "hub-core", "hub-ssh", "xtask"]
    );
}

#[test]
fn known_reads_across_folders() {
    let frame = selected_in_parts(&["crates/hub-sessions/src/pictures/frame.js"]);
    assert_eq!(
        frame.rust,
        rust(&[
            ("hub-core", unit_and(&["basic", "events", "remote_notices"])),
            ("hub-sessions", Pick::All),
        ])
    );
    assert_eq!(frame.vitest, files(&["tests/picture-frame.test.ts"]));
    let elsewhere = selected_in_parts(&["crates/hub-sessions/src/pictures/api.rs"]);
    assert_eq!(elsewhere.vitest, Vitest::None);
    assert_eq!(
        parts(selected(&["web/package.json"])),
        (crates(&["xtask"]), Vitest::All, true, false, false)
    );
}

#[test]
fn mixed_changes_take_the_union() {
    let mixed = [
        "crates/hub-cli/src/main.rs",
        "web/src/api.ts",
        "docs/proxy.md",
    ];
    assert_eq!(
        parts(selected(&mixed)),
        (
            crates(&["hub-cli"]),
            files(&["src/api.ts"]),
            true,
            true,
            false
        )
    );
    assert!(selected(&[&mixed[..], &["Cargo.lock"]].concat()).all);
}

#[test]
fn reasons_lines() {
    for (changed, line) in [
        (
            &["crates/hub-platform/src/lib.rs"][..],
            "changed: crates/hub-platform → testing hub-platform, hub-agent, hub-ssh, xtask \
             (depend on it), e2e, real OS; skipping vitest",
        ),
        (
            &["crates/hub-cli/src/main.rs"],
            "changed: crates/hub-cli → testing hub-cli, e2e, real OS; skipping vitest",
        ),
        (
            &["web/src/api.ts"],
            "changed: web → testing vitest (1 files), e2e; skipping rust tests, real OS",
        ),
        (
            &["web/index.html"],
            "changed: web → testing all vitest, e2e; skipping rust tests, real OS",
        ),
        (
            &["web/e2e/a.spec.ts"],
            "changed: web/e2e → testing e2e; skipping rust tests, vitest, real OS",
        ),
        (
            &["web/package.json"],
            "changed: web → testing xtask (depend on it), all vitest, e2e; skipping real OS",
        ),
        (&["CLAUDE.md", "docs/proxy.md"], "changed: docs → no tests"),
        (
            &[
                "web/src/api.ts",
                "docs/proxy.md",
                "crates/hub-core/src/lib.rs",
                "crates/hub-cli/src/main.rs",
            ],
            "changed: crates/hub-cli, crates/hub-core, docs, web → testing hub-cli, hub-core, \
             vitest (1 files), e2e, real OS",
        ),
        (
            &["Cargo.lock"],
            "testing everything: changed Cargo.lock (shared settings)",
        ),
        (
            &["scripts/install.sh.in", "docs/proxy.md"],
            "testing everything: changed scripts/install.sh.in (not classified)",
        ),
        (
            &[
                "xtask/src/ci.rs",
                "README.md",
                ".github/workflows/ci.yml",
                "Cargo.lock",
                "docs/proxy.md",
            ],
            "testing everything: changed .github/workflows/ci.yml (shared settings) and 2 more",
        ),
        (&[], "no changes since HEAD^1"),
    ] {
        assert_eq!(selected(changed).reasons, line);
    }
    for (why, line) in [
        ("--all", "testing everything: --all"),
        ("HUB_TEST_ALL=1", "testing everything: HUB_TEST_ALL=1"),
        (
            "on CI without HUB_TEST_BASE",
            "testing everything: on CI without HUB_TEST_BASE",
        ),
        (
            "cannot tell what changed: git diff failed: fatal: bad revision 'HEAD^1'",
            "testing everything: cannot tell what changed: git diff failed: fatal: bad revision \
             'HEAD^1'",
        ),
    ] {
        assert_eq!(Selection::everything(why).reasons, line);
    }
}

const BASE_CRATES_METADATA: &str = r#"{
    "workspace_members": ["base", "mask", "hack", "core"],
    "packages": [
        {"id": "base", "name": "hub-base", "manifest_path": "/repo/crates/hub-base/Cargo.toml",
         "dependencies": []},
        {"id": "mask", "name": "hub-mask", "manifest_path": "/repo/crates/hub-mask/Cargo.toml",
         "dependencies": []},
        {"id": "hack", "name": "workspace-hack",
         "manifest_path": "/repo/crates/workspace-hack/Cargo.toml", "dependencies": []},
        {"id": "core", "name": "hub-core", "manifest_path": "/repo/crates/hub-core/Cargo.toml",
         "dependencies": [{"name": "hub-mask", "path": "/repo/crates/hub-mask"}]}
    ]
}"#;

#[test]
fn base_crates_select_everything() {
    let workspace = Workspace::parse(BASE_CRATES_METADATA, "/repo").unwrap();
    let selected = |path: &str| {
        select(
            &[path.to_string()],
            &workspace,
            &ChangedTags::new(),
            "HEAD^1",
            |_| true,
        )
    };
    for path in [
        "crates/hub-base/src/x.rs",
        "crates/hub-mask/src/lib.rs",
        "crates/workspace-hack/Cargo.toml",
    ] {
        assert_eq!(
            selected(path),
            Selection::everything(&format!("changed {path} (base crate)"))
        );
    }
    assert_eq!(
        selected("crates/hub-core/src/lib.rs").rust,
        crates(&["hub-core"])
    );
}

#[test]
fn reasons_name_the_binaries() {
    let binaries = |names: &[&str]| Pick::Binaries(names.iter().map(|n| n.to_string()).collect());
    let line = reasons(
        &BTreeSet::from(["crates/hub-plugins"]),
        &BTreeSet::from(["hub-plugins".to_string()]),
        &BTreeMap::from([
            ("hub-cli".to_string(), binaries(&["cli"])),
            ("hub-core".to_string(), binaries(&["basic", "plugin_flows"])),
            ("hub-plugins".to_string(), Pick::All),
        ]),
        &Vitest::None,
        false,
        false,
    );
    assert_eq!(
        line,
        "changed: crates/hub-plugins → testing hub-plugins, hub-cli (cli), hub-core (basic, \
         plugin_flows) (depend on it); skipping vitest, e2e, real OS"
    );
}

#[test]
fn no_changes_selects_nothing() {
    let none = selected(&[]);
    assert_eq!(none.reasons, "no changes since HEAD^1");
    assert_eq!(parts(none), (Rust::None, Vitest::None, false, false, false));
}

#[test]
fn package_folders_with_either_separator() {
    assert_eq!(
        package_folder("/repo/crates/hub-core/Cargo.toml", "/repo").as_deref(),
        Some("crates/hub-core")
    );
    assert_eq!(
        package_folder(r"F:\src\hub\xtask\Cargo.toml", r"F:\src\hub").as_deref(),
        Some("xtask")
    );
    assert_eq!(package_folder("/repo2/xtask/Cargo.toml", "/repo"), None);
}

#[test]
fn reads_the_workspace_with_the_parts() {
    let workspace = parts_workspace();
    assert_eq!(
        Vec::from_iter(workspace.with_dependents(&BTreeSet::from(["hub-plugins".to_string()]))),
        ["hub-cli", "hub-core", "hub-plugins"]
    );
    assert!(
        workspace
            .tests_of("hub-core")
            .contains(&"basic".to_string())
    );
    assert!(workspace.has_feature("hub-core", "test-hooks"));
}

fn tags_in_parts(name: &str) -> Result<Tags, String> {
    tags::parse(match name {
        "hub-core" => {
            r#"
            auth.uses = ["hub-base"]
            basic.uses = ["hub-files", "hub-plugins", "hub-sessions"]
            events.uses = ["hub-machines", "hub-sessions"]
            files_view.uses = ["hub-files", "hub-machines"]
            plugins_cross.uses = ["hub-machines", "hub-plugins"]
            [remote_notices]
            uses = ["hub-cli", "hub-machines", "hub-sessions"]
            runs_the_executable = "in a container"
            "#
        }
        "hub-cli" => {
            r#"
            manifest.uses = ["hub-cli"]
            real_os.uses = ["hub-cli", "hub-client", "hub-core", "hub-platform"]
            [serve]
            uses = ["hub-cli", "hub-client", "hub-core", "hub-platform"]
            runs_the_executable = "starts it"
            "#
        }
        "hub-machines" => "machines.runs_the_executable = 'in a container'",
        "hub-ssh" => {
            "install_key.runs_the_executable = 'askpass'\nsshd.runs_the_executable = 'in a container'"
        }
        _ => "",
    })
}

fn tagged_workspace() -> Workspace {
    parts_workspace().with_tags(tags_in_parts).unwrap()
}

fn selected_with_rows(changed: &[&str], rows: &[&str]) -> Selection {
    let changed: Vec<String> = changed.iter().map(|p| p.to_string()).collect();
    let rows = rows.iter().map(|row| row.to_string()).collect();
    select(
        &changed,
        &tagged_workspace(),
        &ChangedTags::from([("hub-core".to_string(), rows)]),
        "HEAD^1",
        |_| true,
    )
}

fn selected_in_parts(changed: &[&str]) -> Selection {
    selected_with_rows(changed, &[])
}

fn only(tests: &[&str]) -> Pick {
    Pick::Binaries(tests.iter().map(|test| test.to_string()).collect())
}

fn unit_and(tests: &[&str]) -> Pick {
    Pick::UnitTestsAnd(tests.iter().map(|test| test.to_string()).collect())
}

fn rust(picks: &[(&str, Pick)]) -> Rust {
    Rust::Crates(
        picks
            .iter()
            .map(|(name, pick)| (name.to_string(), pick.clone()))
            .collect(),
    )
}

fn pick_of(path: &str, name: &str) -> Option<Pick> {
    match selected_in_parts(&[path]).rust {
        Rust::Crates(mut crates) => crates.remove(name),
        _ => None,
    }
}

#[test]
fn only_plugins_picks_its_assembly_tests() {
    for path in [
        "crates/hub-plugins/src/x.rs",
        "crates/hub-plugins/migrations/0030_x.sql",
    ] {
        let selection = selected_in_parts(&[path]);
        assert_eq!(
            selection.reasons,
            "changed: crates/hub-plugins → testing hub-plugins, hub-core (unit tests, basic, \
             plugins_cross) (depend on it), e2e; skipping vitest, real OS",
            "{path}"
        );
        assert_eq!(
            parts(selection),
            (
                rust(&[
                    ("hub-core", unit_and(&["basic", "plugins_cross"])),
                    ("hub-plugins", Pick::All),
                ]),
                Vitest::None,
                true,
                false,
                false
            )
        );
    }
}

#[test]
fn only_an_adapter_picks_its_users() {
    assert_eq!(
        selected_in_parts(&["crates/hub-agent-codex/src/x.rs"]).reasons,
        "changed: crates/hub-agent-codex → testing hub-agent-codex, hub-agent, hub-agents, \
         hub-core (unit tests, basic, events, plugins_cross, remote_notices), hub-plugins, \
         hub-sessions, xtask (depend on it), e2e; skipping vitest, real OS"
    );
}

#[test]
fn the_base_picks_everything() {
    assert_eq!(
        selected_in_parts(&["crates/hub-base/src/x.rs"]),
        Selection::everything("changed crates/hub-base/src/x.rs (base crate)")
    );
}

#[test]
fn a_test_file_of_the_core_picks_only_itself() {
    for path in [
        "crates/hub-core/tests/auth.rs",
        "crates/hub-core/tests/auth/x.rs",
    ] {
        let selection = selected_in_parts(&[path]);
        assert_eq!(
            selection.reasons,
            "changed: crates/hub-core → testing hub-core (auth); skipping vitest, e2e, real OS"
        );
        assert_eq!(selection.rust, rust(&[("hub-core", only(&["auth"]))]));
    }
    assert_eq!(
        selected_in_parts(&["crates/hub-cli/tests/manifest.rs"]).rust,
        rust(&[("hub-cli", only(&["manifest"]))])
    );
    assert_eq!(
        selected_in_parts(&[
            "crates/hub-core/tests/auth.rs",
            "crates/hub-plugins/src/x.rs"
        ])
        .rust,
        rust(&[
            ("hub-core", unit_and(&["auth", "basic", "plugins_cross"])),
            ("hub-plugins", Pick::All),
        ])
    );
}

#[test]
fn the_core_itself_picks_all_its_tests() {
    for path in [
        "crates/hub-core/src/server.rs",
        "crates/hub-core/Cargo.toml",
        "crates/hub-core/tests/common/mod.rs",
        "crates/hub-core/tests/fixtures/hub-0.18.0/hub.db",
        "crates/hub-core/tests/gone.rs",
    ] {
        assert_eq!(
            selected_in_parts(&[path]).rust,
            rust(&[
                ("hub-cli", unit_and(&["real_os", "serve"])),
                ("hub-core", Pick::All),
                ("hub-machines", only(&["machines"])),
                ("hub-ssh", only(&["install_key", "sshd"])),
            ]),
            "{path}"
        );
    }
}

#[test]
fn a_changed_tag_picks_its_row() {
    let tags = "crates/hub-core/tests/tags.toml";
    assert_eq!(
        selected_with_rows(&[tags], &["events", "gone"]).rust,
        rust(&[("hub-core", only(&["events"]))])
    );
    assert_eq!(
        selected_with_rows(&[tags], &[]).reasons,
        "changed: crates/hub-core → no tests"
    );

    let parse = |tags: &str| tags::parse(tags).unwrap();
    let before = parse("a.uses = ['x']\nb.uses = ['x']\nc.uses = ['x']");
    let now = parse("# moved\nb.uses = ['x', 'y']\na.uses = ['x']\nd.uses = ['x']");
    assert_eq!(Vec::from_iter(changed_tags(&before, &now)), ["b", "c", "d"]);
}

fn selected_with_settings(
    changed: &[&str],
    settings: &[(&str, Result<&[&str], &str>)],
) -> Selection {
    let changed: Vec<String> = changed.iter().map(|p| p.to_string()).collect();
    let settings = settings
        .iter()
        .map(|(path, crates)| {
            let crates = crates
                .map(|names| names.iter().map(|name| name.to_string()).collect())
                .map_err(String::from);
            (path.to_string(), crates)
        })
        .collect();
    super::select(
        &changed,
        &tagged_workspace(),
        &ChangedTags::new(),
        &settings,
        "HEAD^1",
        |_| true,
    )
}

#[test]
fn changed_settings_pick_like_a_change_to_their_crates() {
    for name in ["hub-cli", "hub-core", "hub-plugins", "hub-http"] {
        for path in ["Cargo.lock", "Cargo.toml"] {
            let by_settings = selected_with_settings(&[path], &[(path, Ok(&[name]))]);
            let by_source = selected_in_parts(&[&format!("crates/{name}/src/x.rs")]);
            assert_eq!(
                by_settings.reasons,
                by_source.reasons.replace(&format!("crates/{name}"), path)
            );
            assert_eq!(parts(by_settings), parts(by_source), "{path}: {name}");
        }
    }
    assert_eq!(
        selected_with_settings(&["Cargo.toml"], &[("Cargo.toml", Ok(&[]))]).reasons,
        "changed: Cargo.toml → no tests"
    );
}

#[test]
fn changed_settings_add_to_the_other_changes() {
    let by_settings = selected_with_settings(
        &[
            "Cargo.lock",
            "Cargo.toml",
            "crates/hub-cli/tests/manifest.rs",
        ],
        &[
            ("Cargo.lock", Ok(&["hub-cli"])),
            ("Cargo.toml", Ok(&["hub-files"])),
        ],
    );
    let by_source = selected_in_parts(&["crates/hub-cli/src/x.rs", "crates/hub-files/src/x.rs"]);
    assert_eq!(parts(by_settings), parts(by_source));
}

#[test]
fn settings_that_reach_every_crate_pick_everything() {
    for (crates, why) in [
        (
            Ok(&["hub-cli", "workspace-hack"][..]),
            "base crate workspace-hack",
        ),
        (
            Err("cannot read: git show failed"),
            "cannot read: git show failed",
        ),
        (Err("workspace.package"), "workspace.package"),
    ] {
        assert_eq!(
            selected_with_settings(&["Cargo.lock"], &[("Cargo.lock", crates)]),
            Selection::everything(&format!("changed Cargo.lock ({why})"))
        );
    }
}

#[test]
fn the_e2e_files_of_xtask_pick_its_tests_and_e2e() {
    for path in [
        "xtask/src/dist.rs",
        "xtask/src/e2e.rs",
        "xtask/src/e2e/tests.rs",
        "xtask/src/e2e_imports.rs",
        "xtask/src/e2e_report.rs",
        "xtask/src/e2e_report/tests.rs",
    ] {
        assert_eq!(
            selected_in_parts(&[path]).reasons,
            "changed: xtask → testing xtask, e2e; skipping vitest, real OS",
            "{path}"
        );
        assert_eq!(
            parts(selected_in_parts(&[path])),
            (crates(&["xtask"]), Vitest::None, true, false, false),
            "{path}"
        );
    }
}

#[test]
fn the_files_that_only_xtask_uses_pick_its_tests() {
    for path in [
        "xtask/release-features.txt",
        "xtask/src/hakari/tests.rs",
        "xtask/src/kinds.rs",
        "xtask/src/layers.rs",
        "xtask/src/layers/tests.rs",
        "xtask/src/platform.rs",
        "xtask/src/release/mod.rs",
        "xtask/src/smoke.rs",
        "xtask/src/web_tarball.rs",
        "xtask/src/workflows.rs",
    ] {
        assert_eq!(
            parts(selected_in_parts(&[path])),
            (crates(&["xtask"]), Vitest::None, false, false, false),
            "{path}"
        );
    }
}

#[test]
fn the_other_files_of_xtask_pick_everything() {
    for path in [
        "xtask/Cargo.toml",
        "xtask/src/changes.rs",
        "xtask/src/changes/settings.rs",
        "xtask/src/ci.rs",
        "xtask/src/ci/tests.rs",
        "xtask/src/empty_binaries.rs",
        "xtask/src/hakari.rs",
        "xtask/src/junit.rs",
        "xtask/src/main.rs",
        "xtask/src/new.rs",
        "xtask/src/nextest.rs",
        "xtask/src/rust_report.rs",
        "xtask/src/scripts/mod.rs",
        "xtask/src/slowest.rs",
        "xtask/src/tags.rs",
        "xtask/src/version.rs",
        "xtask/src/warm.rs",
        "xtask/testdata/e2e-report.json",
    ] {
        assert_eq!(
            selected_in_parts(&["xtask/src/e2e.rs", path]),
            Selection::everything(&format!("changed {path} (shared settings)"))
        );
    }
}

#[test]
fn basic_runs_for_every_product_change() {
    for name in tagged_workspace().names() {
        let path = format!("crates/{name}/src/x.rs");
        let selection = selected_in_parts(&[&path]);
        let basic = match &selection.rust {
            Rust::All => true,
            Rust::None => false,
            Rust::Crates(crates) => match crates.get("hub-core") {
                Some(Pick::All) => true,
                Some(Pick::UnitTestsAnd(tests)) => tests.contains(&"basic".to_string()),
                Some(Pick::Binaries(_)) | None => false,
            },
        };
        assert!(basic, "{path}: {}", selection.reasons);
    }
    assert_eq!(selected_in_parts(&["web/src/api.ts"]).rust, Rust::None);
    assert_eq!(
        selected_in_parts(&["web/package.json"]).rust,
        crates(&["xtask"])
    );
}

#[test]
fn the_executable_tests_run_by_their_roll_call() {
    let of_cli = |path| pick_of(path, "hub-cli");
    let starts_it = Some(unit_and(&["real_os", "serve"]));
    assert_eq!(of_cli("crates/hub-client/src/x.rs"), starts_it);
    assert_eq!(of_cli("crates/hub-platform/src/x.rs"), starts_it);
    assert_eq!(of_cli("crates/hub-core/src/x.rs"), starts_it);
    assert_eq!(of_cli("crates/hub-cli/src/x.rs"), Some(Pick::All));
    assert_eq!(of_cli("crates/hub-machines/src/x.rs"), None);
    assert_eq!(of_cli("crates/hub-ssh/src/x.rs"), Some(unit_and(&[])));

    for path in ["crates/hub-core/src/x.rs", "crates/hub-cli/src/x.rs"] {
        assert_eq!(pick_of(path, "hub-machines"), Some(only(&["machines"])));
        assert_eq!(
            pick_of(path, "hub-ssh"),
            Some(only(&["install_key", "sshd"]))
        );
    }
    let ssh = "crates/hub-ssh/src/x.rs";
    assert_eq!(pick_of(ssh, "hub-ssh"), Some(Pick::All));
    assert_eq!(pick_of(ssh, "hub-machines"), Some(Pick::All));
    assert_eq!(pick_of("crates/hub-files/src/x.rs", "hub-machines"), None);
    assert_eq!(
        pick_of("crates/hub-cli/tests/serve.rs", "hub-machines"),
        None
    );

    let notices = |path| match pick_of(path, "hub-core") {
        Some(Pick::UnitTestsAnd(tests)) => tests.contains(&"remote_notices".to_string()),
        pick => panic!("{path}: {pick:?}"),
    };
    assert!(notices("crates/hub-sessions/src/x.rs"));
    assert!(notices("crates/hub-machines/src/x.rs"));
    assert!(notices("crates/hub-cli/src/x.rs"));
    assert!(!notices("crates/hub-plugins/src/x.rs"));
}

#[test]
fn e2e_and_real_os_follow_the_crates() {
    for (path, e2e, real_os) in [
        ("crates/hub-cli/src/x.rs", true, true),
        ("crates/hub-client/src/x.rs", true, true),
        ("crates/hub-core/src/x.rs", true, true),
        ("crates/hub-platform/src/x.rs", true, true),
        ("crates/hub-files/src/x.rs", true, false),
        ("crates/hub-http/src/x.rs", true, true),
        ("crates/hub-ssh/src/x.rs", true, false),
        ("crates/hub-core/tests/auth.rs", false, false),
        ("crates/hub-cli/tests/real_os.rs", false, true),
        ("docs/proxy.md", false, false),
    ] {
        let selection = selected_in_parts(&[path]);
        assert_eq!(
            (selection.e2e, selection.real_os),
            (e2e, real_os),
            "{path}: {}",
            selection.reasons
        );
    }
}

#[test]
fn metadata_errors_name_the_field() {
    let error = |json: &str| Workspace::parse(json, "/repo").err().unwrap();
    assert!(error("no").starts_with("not JSON: "));
    assert_eq!(
        error(r#"{"packages": []}"#),
        "workspace_members is missing or not a list"
    );
    assert_eq!(
        error(r#"{"workspace_members": ["a"], "packages": [{"id": "a", "name": "a"}]}"#),
        "packages[0].manifest_path is missing or not text"
    );
}

#[test]
fn how_to_start() {
    let start = |all, test_all: Option<&str>, test_base: Option<&str>, ci| {
        super::how_to_start(
            all,
            test_all.map(String::from),
            test_base.map(String::from),
            ci,
        )
    };
    let everything = |why: &str| Start::Everything(why.to_string());
    let since = |rev: &str| Start::Since(Base::Rev(rev.to_string()));

    assert_eq!(start(true, None, None, false), everything("--all"));
    assert_eq!(
        start(true, Some("1"), Some("HEAD^1"), true),
        everything("--all")
    );
    assert_eq!(
        start(false, Some("1"), Some("HEAD^1"), true),
        everything("HUB_TEST_ALL=1")
    );
    assert_eq!(
        start(false, Some("0"), None, false),
        everything("HUB_TEST_ALL=0")
    );
    let no_base = everything("on CI without HUB_TEST_BASE");
    assert_eq!(start(false, None, None, true), no_base);
    assert_eq!(start(false, Some(""), Some(""), true), no_base);
    assert_eq!(
        start(false, Some(""), Some("HEAD^1"), true),
        since("HEAD^1")
    );
    assert_eq!(start(false, None, Some("abc"), false), since("abc"));
    for empty in [None, Some("")] {
        assert_eq!(
            start(false, empty, empty, false),
            Start::Since(Base::Master)
        );
    }
}

#[test]
fn cannot_tell_runs_everything() {
    let error = "git diff failed: fatal: bad revision 'no-such-rev'";
    assert_eq!(
        or_everything(Err(error.to_string())),
        Selection::everything(&format!("cannot tell what changed: {error}"))
    );
    assert_eq!(or_everything(Ok(selected(&[]))), selected(&[]));
}

#[test]
fn reads_git_output() {
    let diff = diff_paths("docs/proxy.md\0a b/c d.txt\0");
    assert_eq!(diff, ["docs/proxy.md", "a b/c d.txt"]);
    assert_eq!(diff_paths(""), [""; 0]);

    let status = status_paths(
        " M docs/proxy.md\0A  added.rs\0 D deleted.rs\0R  new name.rs\0old name.rs\0\
         ?? n/s p.txt\0C  copy.rs\0source.rs\0",
    )
    .unwrap();
    assert_eq!(
        status,
        [
            "docs/proxy.md",
            "added.rs",
            "deleted.rs",
            "new name.rs",
            "old name.rs",
            "n/s p.txt",
            "copy.rs",
            "source.rs",
        ]
    );
    assert_eq!(status_paths(""), Ok(vec![]));
    assert_eq!(
        status_paths("M\0"),
        Err("git status failed: cannot read \"M\"".to_string())
    );

    assert_eq!(
        merge_paths(diff, status),
        [
            "a b/c d.txt",
            "added.rs",
            "copy.rs",
            "deleted.rs",
            "docs/proxy.md",
            "n/s p.txt",
            "new name.rs",
            "old name.rs",
            "source.rs",
        ]
    );
}

#[test]
fn github_output_lines() {
    assert_eq!(
        super::github_output_lines(&selected(&["web/src/api.ts"])),
        "e2e=true\nreal_os=false\n"
    );
    assert_eq!(
        super::github_output_lines(&selected(&["docs/proxy.md"])),
        "e2e=false\nreal_os=false\n"
    );
    assert_eq!(
        super::github_output_lines(&Selection::everything("--all")),
        "e2e=true\nreal_os=true\n"
    );
}

#[test]
fn appends_to_github_output() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("output");
    std::fs::write(&path, "existing\n").unwrap();
    append_github_output(path.as_os_str(), &selected(&["web/src/api.ts"])).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "existing\ne2e=true\nreal_os=false\n"
    );
}

#[test]
fn take_all_flag() {
    let list = |args: &[&str]| args.iter().map(|a| a.to_string()).collect::<Vec<_>>();
    let take = |args: &[&str]| take_all(&list(args));
    assert_eq!(take(&[]), Some((false, vec![])));
    assert_eq!(take(&["--all"]), Some((true, vec![])));
    let workers = list(&["--workers", "3"]);
    assert_eq!(take(&["--workers", "3"]), Some((false, workers.clone())));
    assert_eq!(
        take(&["--workers", "3", "--all"]),
        Some((true, workers.clone()))
    );
    assert_eq!(take(&["--all", "--workers", "3"]), Some((true, workers)));
    assert_eq!(take(&["--all", "--all"]), None);
    assert_eq!(take(&["--bogus"]), Some((false, list(&["--bogus"]))));
}

fn os_only(selection: &Selection) -> Selection {
    limited(selection, Some("1".to_string()))
}

#[test]
fn os_only_keeps_hub_platform_and_the_tests_that_run_the_executable() {
    for (path, kept) in [
        (
            "crates/hub-platform/src/x.rs",
            rust(&[
                ("hub-cli", only(&["serve"])),
                ("hub-core", only(&["remote_notices"])),
                ("hub-machines", only(&["machines"])),
                ("hub-platform", Pick::All),
                ("hub-ssh", only(&["install_key", "sshd"])),
            ]),
        ),
        (
            "crates/hub-core/src/x.rs",
            rust(&[
                ("hub-cli", only(&["serve"])),
                ("hub-core", only(&["remote_notices"])),
                ("hub-machines", only(&["machines"])),
                ("hub-ssh", only(&["install_key", "sshd"])),
            ]),
        ),
        (
            "crates/hub-cli/tests/serve.rs",
            rust(&[("hub-cli", only(&["serve"]))]),
        ),
    ] {
        assert_eq!(os_only(&selected_in_parts(&[path])).rust, kept, "{path}");
    }
}

#[test]
fn os_only_adds_no_test_that_was_not_selected() {
    let selection = selected_in_parts(&["crates/hub-plugins/src/x.rs"]);
    assert_eq!(
        selection.rust,
        rust(&[
            ("hub-core", unit_and(&["basic", "plugins_cross"])),
            ("hub-plugins", Pick::All),
        ])
    );
    assert_eq!(os_only(&selection).rust, Rust::None);
}

#[test]
fn os_only_runs_no_vitest_and_leaves_the_other_jobs_alone() {
    for path in ["web/src/api.ts", "web/index.html", "web/package.json"] {
        let selection = selected_in_parts(&[path, "crates/hub-cli/src/x.rs"]);
        assert_ne!(selection.vitest, Vitest::None, "{path}");
        let limited = os_only(&selection);
        assert_eq!(limited.vitest, Vitest::None, "{path}");
        assert_eq!(
            (limited.e2e, limited.real_os),
            (selection.e2e, selection.real_os),
            "{path}"
        );
    }
}

#[test]
fn os_only_does_not_limit_everything() {
    for why in ["HUB_TEST_ALL=1", "changed Cargo.lock (shared settings)"] {
        let everything = Selection::everything(why);
        let limited = os_only(&everything);
        assert_eq!(
            limited.reasons,
            format!("testing everything: {why}; Windows PR: everything, not OS-related only")
        );
        assert_eq!(parts(limited), parts(everything));
    }
}

#[test]
fn os_only_is_off_when_not_set_or_empty() {
    let selection = selected_in_parts(&["crates/hub-core/src/x.rs", "web/src/api.ts"]);
    for off in [None, Some(String::new())] {
        assert_eq!(limited(&selection, off), selection);
    }
}

#[test]
fn os_only_says_what_it_skips() {
    for (changed, added) in [
        (
            &["crates/hub-plugins/src/x.rs"][..],
            ", skipping 2 crates; no rust tests",
        ),
        (
            &["crates/hub-cli/src/x.rs", "web/src/api.ts"],
            ", skipping vitest; testing hub-cli (serve), hub-core (remote_notices), \
             hub-machines (machines), hub-ssh (install_key, sshd)",
        ),
        (
            &[
                "crates/hub-files/src/x.rs",
                "crates/hub-cli/tests/serve.rs",
                "web/src/api.ts",
            ],
            ", skipping 4 crates and vitest; testing hub-cli (serve), hub-core (remote_notices)",
        ),
        (&["docs/proxy.md"], "; no rust tests"),
    ] {
        let selection = selected_in_parts(changed);
        assert_eq!(
            os_only(&selection).reasons,
            format!("{}; Windows PR: OS-related only{added}", selection.reasons)
        );
    }
}
