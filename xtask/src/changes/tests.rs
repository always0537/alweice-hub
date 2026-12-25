use super::*;

/// `cargo metadata --format-version 1 --no-deps` at ad529e8, recorded 2026-12-25; only the fields
/// `Workspace::parse` reads, with the repo root as `/repo` and `/` for `\`.
const METADATA: &str = include_str!("../../testdata/cargo-metadata.json");

fn workspace() -> Workspace {
    Workspace::parse(METADATA, "/repo").unwrap()
}

fn select_with(changed: &[&str], exists: impl Fn(&str) -> bool) -> Selection {
    let changed: Vec<String> = changed.iter().map(|p| p.to_string()).collect();
    select(&changed, &workspace(), "HEAD^1", exists)
}

fn selected(changed: &[&str]) -> Selection {
    select_with(changed, |_| true)
}

fn crates(names: &[&str]) -> Rust {
    Rust::Crates(names.iter().map(|n| n.to_string()).collect())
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
                "hub-platform",
                "hub-ssh",
                "xtask",
            ][..],
        ),
        ("crates/hub-cli/src/main.rs", &["hub-cli"]),
        // hub-core and hub-ssh only have it as a dev-dependency.
        (
            "crates/hub-client/src/lib.rs",
            &["hub-cli", "hub-client", "hub-core", "hub-ssh", "xtask"],
        ),
    ] {
        assert_eq!(selected(&[path]).rust, crates(expected), "{path}");
    }
}

#[test]
fn known_reads_across_folders() {
    let migration = selected(&["crates/hub-core/migrations/0002_agents.sql"]);
    assert_eq!(
        migration.rust,
        crates(&["hub-agent", "hub-cli", "hub-core"]),
        "not xtask, which depends on hub-agent"
    );
    let frame = selected(&["crates/hub-core/src/pictures/frame.js"]);
    assert_eq!(frame.rust, crates(&["hub-cli", "hub-core"]));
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
            "changed: crates/hub-platform → testing hub-platform, hub-agent, hub-cli, hub-core, \
             hub-ssh, xtask (depend on it), e2e, real OS; skipping vitest",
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
