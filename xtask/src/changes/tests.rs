use super::*;

/// `cargo metadata --format-version 1 --no-deps` at ad529e8, recorded 2026-12-25; only the fields
/// `Workspace::parse` reads, with the repo root as `/repo` and `/` for `\`.
const METADATA: &str = include_str!("../../testdata/cargo-metadata.json");

/// The same at d05f9ef, recorded 2026-12-29: the workspace with a crate for each part.
const PARTS_METADATA: &str = include_str!("../../testdata/cargo-metadata-parts.json");

fn workspace() -> Workspace {
    Workspace::parse(METADATA, "/repo").unwrap()
}

fn parts_workspace() -> Workspace {
    Workspace::parse(PARTS_METADATA, "/repo").unwrap()
}

fn select_with(changed: &[&str], exists: impl Fn(&str) -> bool) -> Selection {
    let changed: Vec<String> = changed.iter().map(|p| p.to_string()).collect();
    select(&changed, &workspace(), "HEAD^1", exists)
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

/// Everything but `reasons`.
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
            (
                crates(&[
                    "hub-cli",
                    "hub-core",
                    "hub-machines",
                    "hub-ssh",
                    "hub-transfers",
                ]),
                Vitest::None,
                true,
                true,
                false,
            ),
        ),
        (
            "crates/hub-cli/notes.md",
            (
                crates(&[
                    "hub-cli",
                    "hub-core",
                    "hub-machines",
                    "hub-ssh",
                    "hub-transfers",
                ]),
                Vitest::None,
                true,
                true,
                false,
            ),
        ),
        ("docs/proxy.md", (none(), Vitest::None, false, false, false)),
        (
            "prd/a/picture.png",
            (none(), Vitest::None, false, false, false),
        ),
        ("CLAUDE.md", (none(), Vitest::None, false, false, false)),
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
        "README.md",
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
            &[
                "hub-agent",
                "hub-cli",
                "hub-core",
                "hub-machines",
                "hub-platform",
                "hub-ssh",
                "hub-transfers",
                "xtask",
            ][..],
        ),
        // None of the others depends on hub-cli; their tests run its executable.
        (
            "crates/hub-cli/src/main.rs",
            &[
                "hub-cli",
                "hub-core",
                "hub-machines",
                "hub-ssh",
                "hub-transfers",
            ],
        ),
        // hub-ssh does not depend on hub-agent, but the executable does.
        (
            "crates/hub-agent/src/lib.rs",
            &[
                "hub-agent",
                "hub-cli",
                "hub-core",
                "hub-machines",
                "hub-ssh",
                "hub-transfers",
                "xtask",
            ],
        ),
        (
            "crates/hub-client/src/lib.rs",
            &[
                "hub-cli",
                "hub-client",
                "hub-core",
                "hub-machines",
                "hub-ssh",
                "hub-transfers",
                "xtask",
            ],
        ),
    ] {
        assert_eq!(selected(&[path]).rust, crates(expected), "{path}");
    }
    // Without the tests that run the executable: hub-core and hub-ssh only have hub-client as a
    // dev-dependency.
    assert_eq!(
        Vec::from_iter(workspace().with_dependents(&BTreeSet::from(["hub-client".to_string()]))),
        ["hub-cli", "hub-client", "hub-core", "hub-ssh", "xtask"]
    );
}

#[test]
fn known_reads_across_folders() {
    let migration = selected(&["crates/hub-core/migrations/0002_agents.sql"]);
    assert_eq!(
        migration.rust,
        crates(&[
            "hub-agent",
            "hub-cli",
            "hub-core",
            "hub-machines",
            "hub-ssh",
            "hub-transfers"
        ]),
        "not xtask, which depends on hub-agent"
    );
    let frame = selected(&["crates/hub-core/src/pictures/frame.js"]);
    assert_eq!(
        frame.rust,
        crates(&[
            "hub-cli",
            "hub-core",
            "hub-machines",
            "hub-ssh",
            "hub-transfers"
        ])
    );
    assert_eq!(frame.vitest, files(&["tests/picture-frame.test.ts"]));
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
            crates(&[
                "hub-cli",
                "hub-core",
                "hub-machines",
                "hub-ssh",
                "hub-transfers"
            ]),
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
            "changed: crates/hub-platform → testing hub-platform, hub-agent, hub-cli, hub-core, \
             hub-machines, hub-ssh, hub-transfers, xtask (depend on it), e2e, real OS; skipping vitest",
        ),
        (
            &["crates/hub-cli/src/main.rs"],
            "changed: crates/hub-cli → testing hub-cli, hub-core, hub-machines, hub-ssh, \
             hub-transfers (depend on it), e2e, real OS; skipping vitest",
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
             hub-machines, hub-ssh, hub-transfers (depend on it), vitest (1 files), e2e, real OS",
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
            "testing everything: changed .github/workflows/ci.yml (shared settings) and 3 more",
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

/// Fields of `cargo metadata` for a workspace that has the base crates.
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
    let selected = |path: &str| select(&[path.to_string()], &workspace, "HEAD^1", |_| true);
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
