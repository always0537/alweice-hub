use super::*;

const PASSED: &str = include_str!("../../testdata/nextest-junit/passed.xml");
const FAILED: &str = include_str!("../../testdata/nextest-junit/failed.xml");
const TIMEOUT: &str = include_str!("../../testdata/nextest-junit/timeout.xml");
const SKIPPED: &str = include_str!("../../testdata/nextest-junit/skipped.xml");

const RELEASE: &str = "rust tests (release build)";

fn env(runner_os: Option<&str>) -> Env {
    Env {
        github_actions: Some("true".to_string()),
        runner_os: runner_os.map(String::from),
        os: "windows",
    }
}

fn case(binary: &str, name: &str, ms: u64, outcome: Outcome) -> TestCase {
    TestCase {
        binary: binary.to_string(),
        name: name.to_string(),
        ms,
        outcome,
    }
}

fn three() -> Vec<TestCase> {
    vec![
        case("hub-core", "a::quick", 40, Outcome::Passed),
        case("hub-core", "a::ignored", 0, Outcome::Skipped),
        case(
            "hub-core::machines_update",
            "slow|er",
            86_249,
            Outcome::Passed,
        ),
    ]
}

/// A full run that passed.
fn run<'a>(step: &'a str, cases: &'a [TestCase], ms: u64) -> Run<'a> {
    Run {
        step,
        cases,
        ms,
        complete: true,
        all: true,
    }
}

#[test]
fn rust_report_reads_the_samples() {
    let test = |name: &str, ms| Test {
        name: format!("tests::{name}"),
        location: "sample".to_string(),
        ms,
    };
    for (xml, total, finished) in [
        (PASSED, 1, vec![test("passes", 114)]),
        (FAILED, 2, vec![test("fails", 331), test("passes", 336)]),
        (TIMEOUT, 2, vec![test("passes", 463), test("hangs", 2064)]),
        (SKIPPED, 2, vec![test("passes", 421)]),
    ] {
        let cases = junit::parse(xml).unwrap();
        for step in [WORKSPACE, RELEASE] {
            let run = run(step, &cases, 0);
            assert_eq!((run.total(), run.finished()), (total, finished.clone()));
        }
    }
}

#[test]
fn real_os_total_leaves_out_skipped() {
    let cases = junit::parse(SKIPPED).unwrap();
    assert_eq!(run(REAL_OS, &cases, 0).total(), 1);
}

#[test]
fn stdout_complete_with_budget() {
    let cases = three();
    assert_eq!(
        render(&run(WORKSPACE, &cases, 432_999), &env(Some("Linux"))).stdout,
        [
            "rust tests report: 3 tests, 7m12s (budget 16m00s), slowest 2:",
            "  86.2s  hub-core::machines_update  slow|er",
            "  0.0s  hub-core  a::quick",
        ]
    );
    for (step, os, first) in [
        (
            WORKSPACE,
            None,
            "rust tests report: 3 tests, 0m01s (budget 19m00s), slowest 2:",
        ),
        (
            REAL_OS,
            Some("Linux"),
            "rust tests (real OS) report: 2 tests, 0m01s (budget 5m00s), slowest 2:",
        ),
        (
            REAL_OS,
            Some("Windows"),
            "rust tests (real OS) report: 2 tests, 0m01s (budget 2m00s), slowest 2:",
        ),
    ] {
        assert_eq!(render(&run(step, &cases, 1000), &env(os)).stdout[0], first);
    }
}

#[test]
fn stdout_complete_without_budget() {
    let cases = three();
    let first = |run: &Run, os| render(run, &env(Some(os))).stdout[0].clone();
    assert_eq!(
        first(&run(RELEASE, &cases, 1000), "Linux"),
        "rust tests (release build) report: 3 tests, 0m01s, slowest 2:"
    );
    let line = "rust tests report: 3 tests, 0m01s, slowest 2:";
    assert_eq!(first(&run(WORKSPACE, &cases, 1000), "macOS"), line);
    let selected = Run {
        all: false,
        ..run(WORKSPACE, &cases, 1000)
    };
    assert_eq!(first(&selected, "Linux"), line);
}

#[test]
fn stdout_incomplete() {
    for (xml, tests) in [
        (
            FAILED,
            [
                "  0.3s  sample  tests::passes",
                "  0.3s  sample  tests::fails",
            ],
        ),
        (
            TIMEOUT,
            [
                "  2.1s  sample  tests::hangs",
                "  0.5s  sample  tests::passes",
            ],
        ),
    ] {
        let mut cases = junit::parse(xml).unwrap();
        cases.push(case("sample", "tests::ignored", 0, Outcome::Skipped));
        let failed = Run {
            complete: false,
            ..run(WORKSPACE, &cases, 1000)
        };
        let stdout = render(&failed, &env(Some("Linux"))).stdout;
        assert_eq!(
            stdout[0],
            "rust tests report: incomplete (some tests failed), 2 of 3 finished, slowest 2 of them:"
        );
        assert_eq!(stdout[1..], tests);
    }
}

const TABLE: &str = "\
| # | 時間 | 測試 | 位置 |
| ---: | ---: | :--- | :--- |
| 1 | 86.2s | slow\\|er | hub-core::machines_update |
| 2 | 0.0s | a::quick | hub-core |
";

#[test]
fn summary_markdown() {
    let cases = three();
    assert_eq!(
        render(&run(WORKSPACE, &cases, 432_999), &env(Some("Linux"))).markdown,
        format!(
            "\n### rust tests：最慢的 2 個測試（Linux）\n\n3 個測試，跑測試 7m12s（預算 16m00s）\n\n{TABLE}\n"
        )
    );
    assert_eq!(
        render(&run(RELEASE, &cases, 1000), &env(None)).markdown,
        format!(
            "\n### rust tests (release build)：最慢的 2 個測試（windows）\n\n3 個測試，跑測試 0m01s\n\n{TABLE}\n"
        )
    );
    let failed = Run {
        complete: false,
        ..run(WORKSPACE, &cases, 432_999)
    };
    assert_eq!(
        render(&failed, &env(Some("Windows"))).markdown,
        format!(
            "\n### rust tests：最慢的 2 個測試（Windows）\n\n有測試失敗，3 個裡跑完 2 個，只列跑完的\n\n{TABLE}\n"
        )
    );
}

#[test]
fn summary_is_appended_when_there_is_one() {
    let cases = three();
    let run = run(WORKSPACE, &cases, 1000);
    let env = env(Some("Linux"));
    let output = render(&run, &env);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("summary.md");
    std::fs::write(&path, "existing\n").unwrap();
    for _ in 0..2 {
        assert_eq!(lines(&run, &env, Some(&path)), output.stdout);
    }
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        format!("existing\n{0}{0}", output.markdown)
    );

    assert_eq!(write_summary(&output.markdown, None), Ok(false));
    assert_eq!(lines(&run, &env, None), output.stdout);
}

#[test]
fn a_summary_that_cannot_be_written_is_one_line_before_the_warning() {
    let cases = three();
    let over = run(REAL_OS, &cases, 600_000);
    // A folder cannot be opened as a file.
    let dir = tempfile::tempdir().unwrap();
    let lines = lines(&over, &env(Some("Linux")), Some(dir.path()));
    assert_eq!(lines.len(), 5);
    assert!(
        lines[3].starts_with("rust tests (real OS) report: cannot write the step summary: "),
        "{}",
        lines[3]
    );
    assert!(lines[4].starts_with("::warning "), "{}", lines[4]);
}

#[test]
fn warning_only_when_all_hold() {
    let cases = three();
    let linux = env(Some("Linux"));
    let over = || run(WORKSPACE, &cases, 960_001);
    assert_eq!(
        render(&over(), &linux).warning.as_deref(),
        Some("::warning title=rust tests over budget::Linux rust tests took 16m00s, budget 16m00s")
    );
    assert_eq!(
        render(&run(REAL_OS, &cases, 250_000), &env(Some("Windows")))
            .warning
            .as_deref(),
        Some(
            "::warning title=rust tests over budget::Windows rust tests (real OS) took 4m10s, budget 2m00s"
        )
    );

    let elsewhere = Env {
        github_actions: None,
        ..linux.clone()
    };
    let selected = Run {
        all: false,
        ..over()
    };
    let failed = Run {
        complete: false,
        ..over()
    };
    let release = Run {
        step: RELEASE,
        ..over()
    };
    for (why, run, env) in [
        ("not on GitHub Actions", over(), &elsewhere),
        ("not every test", selected, &linux),
        ("a step without a budget", release, &linux),
        ("an OS without a budget", over(), &env(Some("macOS"))),
        ("a test failed", failed, &linux),
        (
            "the budget exactly",
            run(WORKSPACE, &cases, 960_000),
            &linux,
        ),
    ] {
        assert_eq!(render(&run, env).warning, None, "{why}");
    }
}

#[test]
fn not_run_summary() {
    let env = env(Some("Linux"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("summary.md");
    for step in [WORKSPACE, RELEASE, REAL_OS] {
        not_run(step, &env, Some(&path));
    }
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "\nrust tests（Linux）：這次沒有跑 Rust 測試\n\n\
         \nrust tests (release build)（Linux）：這次沒有跑 Rust 測試\n\n\
         \nrust tests (real OS)（Linux）：這次沒有跑 Rust 測試\n\n"
    );
    assert_eq!(
        summary_error(WORKSPACE, &not_run_markdown(WORKSPACE, &env), None),
        None
    );
}
