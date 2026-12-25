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
