use std::cell::Cell;
use std::time::Duration;

use super::*;
use crate::warm;

const FAILED: &str = include_str!("../../testdata/nextest-junit/failed.xml");
const TIMEOUT: &str = include_str!("../../testdata/nextest-junit/timeout.xml");
const SKIPPED: &str = include_str!("../../testdata/nextest-junit/skipped.xml");

fn recorded(xml: &str) -> Counts {
    junit::counts(&junit::parse(xml).unwrap())
}

#[test]
fn vitest_totals() {
    assert_eq!(count_vitest_total(r#"{"numTotalTests":0}"#), Some(0));
    assert_eq!(count_vitest_total(r#"{"numTotalTests":3}"#), Some(3));
    assert_eq!(count_vitest_total("not json"), None);
}

#[test]
fn rust_test_steps_build_with_the_warm_args() {
    let warm = warm::steps();
    let warm_args = |name: &str| &warm.iter().find(|(n, _)| *n == name).unwrap().1;
    let workspace = warm_args("cargo test --no-run");
    let release = warm_args("cargo test --no-run (release build)");
    let env = |ci| nextest::Env {
        threads: None,
        processors: 4,
        ci,
    };
    for (step, built, only_ignored) in [
        (RustTests::workspace(), workspace, &[][..]),
        (RustTests::release(), release, &[]),
        (
            RustTests::real_os(),
            workspace,
            &["--run-ignored", "only"][..],
        ),
    ] {
        assert_eq!(&step.build_args(), built, "{}", step.name);
        let same = &built[2..];
        for (ci, profile) in [(false, &[][..]), (true, &["--profile", "ci"][..])] {
            assert_eq!(
                step.run_args(2, &env(ci)),
                [
                    &["nextest", "run"][..],
                    same,
                    &["--test-threads", "2"],
                    profile,
                    only_ignored
                ]
                .concat(),
                "{}",
                step.name
            );
        }
    }
}

#[test]
fn counts_line() {
    assert_eq!(
        RustTests::workspace().counts_line(recorded(SKIPPED)),
        "rust tests: 1 passed, 0 failed, 1 skipped"
    );
    assert_eq!(
        RustTests::workspace().counts_line(recorded(TIMEOUT)),
        "rust tests: 1 passed, 1 failed, 0 skipped"
    );
    assert_eq!(
        RustTests::release().counts_line(recorded(FAILED)),
        "rust tests (release build): 1 passed, 1 failed, 0 skipped"
    );
}

#[test]
fn real_os_counts_line() {
    assert_eq!(
        RustTests::real_os().counts_line(recorded(SKIPPED)),
        "rust tests (real OS): 1 passed, 0 failed"
    );
}

#[test]
fn no_report_line() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        RustTests::workspace().read_report(&dir.path().join("junit.xml")),
        Err("rust tests: no report (nextest did not run the tests)".to_string())
    );
}

#[test]
fn unreadable_report_line() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("junit.xml");
    std::fs::write(&path, r#"<testcase classname="a" name="b"/>"#).unwrap();
    assert_eq!(
        RustTests::workspace().read_report(&path),
        Err(format!(
            "rust tests: cannot read {}: testcase[0].time is missing",
            path.display()
        ))
    );
}

fn all() -> Selection {
    Selection::everything("--all")
}

fn only(crates: &[&str], real_os: bool) -> Selection {
    let rust = if crates.is_empty() {
        Rust::None
    } else {
        Rust::Crates(crates.iter().map(|c| (c.to_string(), Pick::All)).collect())
    };
    Selection {
        rust,
        real_os,
        all: false,
        ..all()
    }
}

fn run_with(filterset: Option<&str>) -> Plan {
    Plan::Run {
        filterset: filterset.map(String::from),
    }
}

#[test]
fn rust_tests_follow_the_selection() {
    let tests = RustTests::workspace();
    assert_eq!(tests.plan(&only(&[], false)), Plan::Skip);
    assert_eq!(tests.plan(&all()), run_with(None));
    let filterset = "package(hub-cli) | package(hub-core)";
    assert_eq!(
        tests.plan(&only(&["hub-cli", "hub-core"], true)),
        run_with(Some(filterset))
    );

    assert_eq!(
        tests.build_args(),
        [&["test", "--no-run"][..], &workspace_test_args()].concat()
    );
    let env = nextest::Env {
        threads: None,
        processors: 4,
        ci: true,
    };
    let whole_run = tests.run_args(2, &env);
    assert_eq!(tests.selected_run_args(2, &env, None), whole_run);
    assert_eq!(
        tests.selected_run_args(2, &env, Some(filterset)),
        [whole_run, vec!["-E".to_string(), filterset.to_string()]].concat()
    );
}

fn workspace() -> Workspace {
    let package = |name: &str, kind: &str, tests: &[&str], features: &[&str]| {
        let mut targets = vec![serde_json::json!({"name": name, "kind": [kind]})];
        targets.extend(
            tests
                .iter()
                .map(|test| serde_json::json!({"name": test, "kind": ["test"]})),
        );
        let features: serde_json::Map<_, _> = features
            .iter()
            .map(|feature| (feature.to_string(), serde_json::json!([])))
            .collect();
        serde_json::json!({
            "id": name,
            "name": name,
            "manifest_path": format!("/repo/crates/{name}/Cargo.toml"),
            "dependencies": [],
            "targets": targets,
            "features": features,
        })
    };
    let packages = [
        package("xtask", "bin", &[], &[]),
        package("hub-mask", "lib", &[], &[]),
        package(
            "hub-platform",
            "lib",
            &["user_path", "real_os"],
            &["process", "fake"],
        ),
        package("hub-agent-base", "lib", &[], &["fake", "testing"]),
        package("hub-core", "lib", &["http", "basic"], &["test-hooks"]),
        package("hub-cli", "bin", &["real_os", "password"], &["test-hooks"]),
    ];
    let members: Vec<_> = packages.iter().map(|p| p["id"].clone()).collect();
    let metadata = serde_json::json!({"workspace_members": members, "packages": packages});
    Workspace::parse(&metadata.to_string(), "/repo")
        .unwrap()
        .with_tags(|name| match name {
            "hub-core" => tags::parse("http.runs_the_executable = 'starts it'"),
            _ => Ok(tags::Tags::new()),
        })
        .unwrap()
}

fn picks(crates: &[(&str, Pick)]) -> BTreeMap<String, Pick> {
    crates
        .iter()
        .map(|(name, pick)| (name.to_string(), pick.clone()))
        .collect()
}

fn binaries(names: &[&str]) -> Pick {
    Pick::Binaries(names.iter().map(|n| n.to_string()).collect())
}

fn ci_env() -> nextest::Env {
    nextest::Env {
        threads: None,
        processors: 4,
        ci: true,
    }
}

#[test]
fn selected_build_args() {
    let build = |crates: &[(&str, Pick)]| {
        super::selected_build_args(&picks(crates), &workspace()).join(" ")
    };
    assert_eq!(
        build(&[
            ("xtask", Pick::All),
            ("hub-platform", Pick::All),
            ("hub-agent-base", Pick::All),
            ("hub-core", binaries(&["http"])),
            ("hub-cli", Pick::All),
        ]),
        "test --no-run -p hub-agent-base -p hub-cli -p hub-core -p hub-platform -p xtask \
         --lib --bins --test password --test real_os --test http --test user_path --features \
         hub-agent-base/fake,hub-agent-base/testing,hub-cli/test-hooks,hub-core/test-hooks,\
         hub-platform/fake"
    );
    assert_eq!(
        build(&[("hub-mask", Pick::All), ("xtask", Pick::All)]),
        "test --no-run -p hub-mask -p xtask --lib --bins"
    );
    // `cargo test -p xtask --lib` fails: it has no library.
    assert_eq!(
        build(&[("xtask", Pick::All)]),
        "test --no-run -p xtask --bins"
    );
}

#[test]
fn selected_run_args_match_the_build() {
    let crates = picks(&[("hub-core", Pick::All), ("hub-cli", Pick::All)]);
    let build = super::selected_build_args(&crates, &workspace());
    let part = Part {
        build: crates.clone(),
        run: crates,
    };
    let run = RustTests::workspace().part_run_args(&part, &workspace(), 2, &ci_env());
    let rest = [
        "--test-threads",
        "2",
        "--profile",
        "ci",
        "-E",
        "package(hub-cli) | package(hub-core)",
    ]
    .map(String::from);
    assert_eq!(run[..2], ["nextest", "run"]);
    assert_eq!(run[2..], [&build[2..], &rest].concat());
}

#[test]
fn binaries_filter_by_binary_id() {
    assert_eq!(
        filterset(&picks(&[
            ("hub-core", binaries(&["basic", "http"])),
            ("hub-cli", binaries(&["password"])),
            ("hub-mask", Pick::All),
        ])),
        "binary_id(hub-cli::password) | binary_id(hub-core::basic) | binary_id(hub-core::http) | \
         package(hub-mask)"
    );
}

#[test]
fn the_executable_is_built_with_one_cli_test() {
    let crates = picks(&[("hub-core", binaries(&["http"]))]);
    assert_eq!(
        super::selected_build_args(&crates, &workspace()).join(" "),
        "test --no-run -p hub-cli -p hub-core --lib --bins --test password --test http --features \
         hub-cli/test-hooks,hub-core/test-hooks"
    );
    let part = Part {
        build: crates.clone(),
        run: crates,
    };
    let run = RustTests::workspace().part_run_args(&part, &workspace(), 2, &ci_env());
    assert_eq!(run[run.len() - 2..], ["-E", "binary_id(hub-core::http)"]);
}

fn part_of(crates: &[(&str, Pick)]) -> Selection {
    Selection {
        rust: Rust::Crates(picks(crates)),
        all: false,
        workspace: workspace(),
        ..all()
    }
}

#[test]
fn only_a_selection_of_crates_is_built_alone() {
    let selection = part_of(&[("hub-core", Pick::All)]);
    let part = RustTests::workspace().part(&selection).unwrap();
    assert_eq!(part.build, picks(&[("hub-core", Pick::All)]));
    assert_eq!(part.run, part.build);
    assert_eq!(RustTests::release().part(&selection), None);
    for step in [RustTests::workspace(), RustTests::real_os()] {
        assert_eq!(step.part(&all()), None);
    }
}

#[test]
fn executable_tests_build_the_executable() {
    let build = |pick| super::selected_build_args(&picks(&[("hub-core", pick)]), &workspace());
    let with_the_executable = [
        "-p",
        "hub-cli",
        "--test",
        "password",
        "--features",
        "hub-cli/test-hooks,hub-core/test-hooks",
    ];
    for pick in [Pick::All, binaries(&["basic", "http"])] {
        let args = build(pick);
        for pair in with_the_executable.chunks(2) {
            assert!(
                args.windows(2).any(|args| args == pair),
                "{pair:?}: {args:?}"
            );
        }
    }
    assert_eq!(
        build(binaries(&["basic"])).join(" "),
        "test --no-run -p hub-core --lib --bins --test basic --features hub-core/test-hooks"
    );
}

#[test]
fn ignored_tests_alone_are_left_to_the_real_os_step() {
    let found = empty_binaries::Found {
        only_ignored: ["hub-cli::real_os".to_string()].into(),
        none_ignored: ["hub-cli::password".to_string()].into(),
    };
    let nothing_to_run = |step: RustTests, crates: &[(&str, Pick)]| {
        let part = Part {
            build: picks(crates),
            run: picks(crates),
        };
        step.nothing_to_run(&part, &found)
    };
    let real_os = [("hub-cli", binaries(&["real_os"]))];
    let cli = [("hub-cli", binaries(&["password"]))];
    let only = Some("only #[ignore] tests selected");
    assert_eq!(nothing_to_run(RustTests::workspace(), &real_os), only);
    assert_eq!(nothing_to_run(RustTests::workspace(), &cli), None);
    let no = Some("no #[ignore] tests selected");
    assert_eq!(nothing_to_run(RustTests::real_os(), &cli), no);
    assert_eq!(nothing_to_run(RustTests::real_os(), &real_os), None);
    for crates in [
        &[("hub-cli", binaries(&["password", "real_os"]))][..],
        &[("hub-cli", Pick::All)],
    ] {
        assert_eq!(nothing_to_run(RustTests::workspace(), crates), None);
        assert_eq!(nothing_to_run(RustTests::real_os(), crates), None);
    }
    let unit_tests = |test: &str| [("hub-cli", Pick::UnitTestsAnd(vec![test.to_string()]))];
    for test in ["password", "real_os"] {
        assert_eq!(
            nothing_to_run(RustTests::workspace(), &unit_tests(test)),
            None
        );
    }
    assert_eq!(
        nothing_to_run(RustTests::real_os(), &unit_tests("password")),
        no
    );
    assert_eq!(
        nothing_to_run(RustTests::real_os(), &unit_tests("real_os")),
        None
    );
}

#[test]
fn unit_tests_run_with_the_binaries() {
    let crates = picks(&[("hub-core", Pick::UnitTestsAnd(vec!["basic".to_string()]))]);
    assert_eq!(
        filterset(&crates),
        "(package(hub-core) - kind(test)) | binary_id(hub-core::basic)"
    );
    assert_eq!(
        super::selected_build_args(&crates, &workspace()).join(" "),
        "test --no-run -p hub-core --lib --bins --test basic --features hub-core/test-hooks"
    );
}

#[test]
fn real_os_builds_only_its_two_crates() {
    let tests = RustTests::real_os();
    let selection = part_of(&[
        ("hub-core", Pick::All),
        ("hub-cli", Pick::All),
        ("xtask", Pick::All),
    ]);
    let part = tests.part(&selection).unwrap();
    let build = super::selected_build_args(&part.build, &workspace());
    assert_eq!(
        build.join(" "),
        "test --no-run -p hub-cli -p hub-platform --lib --bins --test password --test real_os \
         --test user_path --features hub-cli/test-hooks,hub-platform/fake"
    );
    let run = tests.part_run_args(&part, &workspace(), 2, &ci_env());
    let rest = [
        "--test-threads",
        "2",
        "--profile",
        "ci",
        "--run-ignored",
        "only",
        "-E",
        "package(hub-cli)",
    ]
    .map(String::from);
    assert_eq!(run[2..], [&build[2..], &rest].concat());

    let neither = part_of(&[("hub-core", Pick::All)]);
    assert!(tests.part(&neither).unwrap().run.is_empty());
}

#[test]
fn clippy_follows_the_selection() {
    let args = |selection: &Selection| selected_clippy_args(selection).map(|args| args.join(" "));
    assert_eq!(args(&all()), Some(clippy_args().join(" ")));
    assert_eq!(args(&only(&[], false)), None);
    assert_eq!(
        args(&part_of(&[("hub-core", Pick::All), ("xtask", Pick::All)])).as_deref(),
        Some(
            "clippy -p hub-cli -p hub-core -p xtask --all-targets --features \
             hub-cli/test-hooks,hub-core/test-hooks -- -D warnings"
        )
    );
}

#[test]
fn selected_but_none_ran_fails() {
    let counts = |passed, failed| Counts {
        passed,
        failed,
        skipped: 5,
    };
    let tests = RustTests::workspace();
    assert_eq!(
        tests.ran_any(counts(0, 0)),
        Err("rust tests: no test ran".to_string())
    );
    assert_eq!(tests.ran_any(counts(1, 0)), Ok(()));
    assert_eq!(tests.ran_any(counts(0, 1)), Ok(()));
}

#[test]
fn release_build_runs_with_hub_client() {
    let tests = RustTests::release();
    assert_eq!(tests.plan(&all()), run_with(None));
    assert_eq!(
        tests.plan(&only(&["hub-cli", "hub-client"], true)),
        run_with(None)
    );
    assert_eq!(tests.plan(&only(&["hub-cli"], true)), Plan::Skip);
    assert_eq!(tests.plan(&only(&[], false)), Plan::Skip);
}

#[test]
fn real_os_follows_the_selection() {
    let tests = RustTests::real_os();
    assert_eq!(tests.plan(&all()), run_with(None));
    assert_eq!(
        tests.plan(&only(&["hub-cli", "hub-core"], true)),
        run_with(Some("package(hub-cli) | package(hub-core)"))
    );
    assert_eq!(tests.plan(&only(&["xtask"], false)), Plan::Skip);
    assert_eq!(tests.plan(&only(&[], false)), Plan::Skip);
}

#[test]
fn vitest_follows_the_selection() {
    let report = Path::new("report.json");
    let args = |selected| vitest_args(selected, report).map(|args| args.join(" "));
    let files = Vitest::Files(vec![
        "src/api.ts".to_string(),
        "tests/a.test.ts".to_string(),
    ]);
    assert_eq!(args(&Vitest::None), None);
    assert_eq!(
        args(&Vitest::All).as_deref(),
        Some("vitest run --reporter=default --reporter=json --outputFile=report.json")
    );
    assert_eq!(
        args(&files).as_deref(),
        Some(
            "vitest related src/api.ts tests/a.test.ts --run --passWithNoTests \
             --reporter=default --reporter=json --outputFile=report.json"
        )
    );

    let ran = Ok("vitest: 3 tests".to_string());
    assert_eq!(vitest_line(&Vitest::All, 3), ran);
    assert_eq!(vitest_line(&files, 3), ran);
    assert_eq!(
        vitest_line(&Vitest::All, 0),
        Err("vitest ran 0 tests".to_string())
    );
    assert_eq!(
        vitest_line(&files, 0),
        Ok("vitest: none selected (no test imports the changed files)".to_string())
    );
}

#[test]
fn times_only_the_nextest_call() {
    let base = Instant::now();
    let clock = Cell::new(0);
    let now = || {
        clock.set(clock.get() + 1000);
        base + Duration::from_millis(clock.get())
    };
    clock.set(50_000);
    let runs = Cell::new(0);
    let (result, ms) = timed(now, || {
        runs.set(runs.get() + 1);
        clock.set(clock.get() + 7000);
        "passed"
    });
    clock.set(90_000);
    assert_eq!((result, ms, runs.get()), ("passed", 8000, 1));
}

#[test]
fn only_clippy_ignores_the_limit_on_the_tests() {
    let selection = part_of(&[("hub-core", Pick::All), ("hub-mask", Pick::All)]);
    let for_tests = part_of(&[("hub-core", binaries(&["http"]))]);
    for &step in STEPS {
        let expected = match step {
            "cargo clippy" => &selection,
            _ => &for_tests,
        };
        assert_eq!(
            selection_of(step, &selection, &for_tests),
            expected,
            "{step}"
        );
    }
}
