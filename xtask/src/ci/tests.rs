use std::cell::Cell;
use std::time::Duration;

use super::*;
use crate::warm;

/// Recorded reports; `junit.rs` tests how they are read.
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
        // After `test --no-run`.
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

/// A selection of `crates`, with the real OS tests or not.
fn only(crates: &[&str], real_os: bool) -> Selection {
    let rust = if crates.is_empty() {
        Rust::None
    } else {
        Rust::Crates(crates.iter().map(|c| c.to_string()).collect())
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
    // What comes before (the build) and after is not counted.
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
