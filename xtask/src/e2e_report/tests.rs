use serde_json::{Value, json};

use super::*;

/// The report recorded after the JSON reporter was added: `cargo xtask e2e --workers 2` on
/// Windows, 112 tests, all passed; only the fields this module reads are kept.
const RECORDED: &str = include_str!("../../testdata/e2e-report.json");

fn result(status: Option<&str>, start: &str, ms: u64) -> Value {
    let mut r = json!({ "startTime": start, "duration": ms });
    if let Some(status) = status {
        r["status"] = json!(status);
    }
    r
}

fn spec(title: &str, file: &str, line: u64, results: Vec<Value>) -> Value {
    json!({ "title": title, "file": file, "line": line, "tests": [{ "results": results }] })
}

fn file_suite(file: &str, specs: Vec<Value>, suites: Option<Vec<Value>>) -> Value {
    let mut s = json!({ "title": file, "file": file, "line": 0, "specs": specs });
    if let Some(suites) = suites {
        s["suites"] = json!(suites);
    }
    s
}

fn report(stats: [u64; 4], duration: u64, suites: Vec<Value>) -> String {
    json!({
        "stats": {
            "startTime": "2026-12-12T10:00:00.000Z",
            "duration": duration,
            "expected": stats[0],
            "unexpected": stats[1],
            "flaky": stats[2],
            "skipped": stats[3],
        },
        "suites": suites,
    })
    .to_string()
}

const T0: &str = "2026-12-12T10:00:00.000Z";

fn names(report: &Report) -> Vec<&str> {
    report.finished.iter().map(|t| t.name.as_str()).collect()
}

#[test]
fn counts_and_finished_tests() {
    let specs = vec![
        spec(
            "passed",
            "a.spec.ts",
            1,
            vec![result(Some("passed"), T0, 100)],
        ),
        spec(
            "failed",
            "a.spec.ts",
            2,
            vec![result(Some("failed"), T0, 200)],
        ),
        spec(
            "timed out",
            "a.spec.ts",
            3,
            vec![result(Some("timedOut"), T0, 300)],
        ),
        spec(
            "skipped",
            "a.spec.ts",
            4,
            vec![result(Some("skipped"), T0, 0)],
        ),
        spec(
            "interrupted",
            "a.spec.ts",
            5,
            vec![result(Some("interrupted"), T0, 50)],
        ),
        spec("no status", "a.spec.ts", 6, vec![result(None, T0, 60)]),
        spec("no result", "a.spec.ts", 7, vec![]),
        spec(
            "retried",
            "a.spec.ts",
            8,
            vec![
                result(Some("failed"), T0, 900),
                result(Some("passed"), T0, 400),
            ],
        ),
        spec(
            "retried then interrupted",
            "a.spec.ts",
            9,
            vec![
                result(Some("passed"), T0, 900),
                result(Some("interrupted"), T0, 10),
            ],
        ),
    ];
    let r = parse(&report(
        [4, 3, 1, 1],
        1,
        vec![file_suite("a.spec.ts", specs, None)],
    ))
    .unwrap();
    assert_eq!(r.total, 9);
    assert_eq!(names(&r), ["passed", "failed", "timed out", "retried"]);
    let times: Vec<u64> = r.finished.iter().map(|t| t.ms).collect();
    assert_eq!(
        times,
        [100, 200, 300, 400],
        "a retried test takes its last result"
    );
}

#[test]
fn e2e_time_spans_first_start_to_last_end() {
    // Across midnight UTC, in an order other than their start times; stats.duration differs.
    let specs = vec![
        spec(
            "c",
            "a.spec.ts",
            3,
            vec![result(Some("passed"), "2026-12-13T00:00:00.250Z", 1000)],
        ),
        spec(
            "a",
            "a.spec.ts",
            1,
            vec![result(Some("passed"), "2026-12-12T23:59:58.500Z", 3000)],
        ),
        spec(
            "b",
            "a.spec.ts",
            2,
            vec![result(Some("passed"), "2026-12-12T23:59:59.000Z", 5000)],
        ),
    ];
    let r = parse(&report(
        [3, 0, 0, 0],
        99_999,
        vec![file_suite("a.spec.ts", specs, None)],
    ))
    .unwrap();
    // 23:59:58.500 to 00:00:04.000 (b's end).
    assert_eq!(r.e2e_ms, 5500);
}

#[test]
fn e2e_time_counts_every_result() {
    // A skipped test and an earlier try of a retried test count too.
    let specs = vec![
        spec(
            "skipped",
            "a.spec.ts",
            1,
            vec![result(Some("skipped"), "2026-12-12T10:00:00.000Z", 0)],
        ),
        spec(
            "retried",
            "a.spec.ts",
            2,
            vec![
                result(Some("failed"), "2026-12-12T10:00:01.000Z", 9000),
                result(Some("passed"), "2026-12-12T10:00:02.000Z", 1000),
            ],
        ),
    ];
    let r = parse(&report(
        [0, 0, 1, 1],
        1,
        vec![file_suite("a.spec.ts", specs, None)],
    ))
    .unwrap();
    assert_eq!(r.e2e_ms, 10_000);
}

#[test]
fn e2e_time_is_zero_without_results() {
    let specs = vec![spec("no result", "a.spec.ts", 1, vec![])];
    let r = parse(&report(
        [0, 0, 0, 1],
        5000,
        vec![file_suite("a.spec.ts", specs, None)],
    ))
    .unwrap();
    assert_eq!(r.e2e_ms, 0);
    assert!(r.finished.is_empty());
    let r = parse(&report([0, 0, 0, 0], 5000, vec![])).unwrap();
    assert_eq!((r.total, r.e2e_ms), (0, 0));
}

#[test]
fn names_skip_the_file_suite() {
    let deep = spec("deep", "a.spec.ts", 30, vec![result(Some("passed"), T0, 1)]);
    let inner = json!({ "title": "inner", "file": "a.spec.ts", "line": 20, "specs": [deep] });
    let middle = spec(
        "middle",
        "a.spec.ts",
        15,
        vec![result(Some("passed"), T0, 1)],
    );
    let outer = json!({
        "title": "outer", "file": "a.spec.ts", "line": 10, "specs": [middle], "suites": [inner],
    });
    let top = spec("top", "a.spec.ts", 5, vec![result(Some("passed"), T0, 1)]);
    let in_folder = spec(
        "in a folder",
        "sub/dir/b.spec.ts",
        12,
        vec![result(Some("passed"), T0, 1)],
    );
    let windows = spec(
        "windows folder",
        "sub\\c.spec.ts",
        7,
        vec![result(Some("passed"), T0, 1)],
    );
    let r = parse(&report(
        [5, 0, 0, 0],
        1,
        vec![
            file_suite("a.spec.ts", vec![top], Some(vec![outer])),
            file_suite("sub/dir/b.spec.ts", vec![in_folder], None),
            file_suite("sub\\c.spec.ts", vec![windows], None),
        ],
    ))
    .unwrap();
    let got: Vec<(&str, &str)> = r
        .finished
        .iter()
        .map(|t| (t.name.as_str(), t.location.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("top", "a.spec.ts:5"),
            ("outer \u{203a} middle", "a.spec.ts:15"),
            ("outer \u{203a} inner \u{203a} deep", "a.spec.ts:30"),
            ("in a folder", "b.spec.ts:12"),
            ("windows folder", "c.spec.ts:7"),
        ]
    );
}

#[test]
fn every_project_of_a_spec_is_a_test() {
    let two = json!({
        "title": "twice", "file": "a.spec.ts", "line": 1,
        "tests": [
            { "results": [result(Some("passed"), T0, 10)] },
            { "results": [result(Some("passed"), T0, 20)] },
        ],
    });
    let r = parse(&report(
        [2, 0, 0, 0],
        1,
        vec![file_suite("a.spec.ts", vec![two], None)],
    ))
    .unwrap();
    assert_eq!(r.finished.len(), 2);
}

fn timed(times: &[u64]) -> Report {
    let specs = times
        .iter()
        .enumerate()
        .map(|(i, &ms)| {
            spec(
                &format!("t{i}"),
                "a.spec.ts",
                i as u64,
                vec![result(Some("passed"), T0, ms)],
            )
        })
        .collect();
    let n = times.len() as u64;
    parse(&report(
        [n, 0, 0, 0],
        1,
        vec![file_suite("a.spec.ts", specs, None)],
    ))
    .unwrap()
}

#[test]
fn slowest_ten_in_order() {
    let r = timed(&[5, 70, 30, 30, 90, 1, 60, 30, 80, 2, 40, 50]);
    let slowest: Vec<(&str, u64)> = r
        .slowest()
        .iter()
        .map(|t| (t.name.as_str(), t.ms))
        .collect();
    assert_eq!(
        slowest,
        [
            ("t4", 90),
            ("t8", 80),
            ("t1", 70),
            ("t6", 60),
            ("t11", 50),
            ("t10", 40),
            // The same time: in the report's order.
            ("t2", 30),
            ("t3", 30),
            ("t7", 30),
            ("t0", 5),
        ]
    );
}

#[test]
fn fewer_than_ten_lists_all() {
    let r = timed(&[10, 30, 20]);
    let slowest: Vec<&str> = r.slowest().iter().map(|t| t.name.as_str()).collect();
    assert_eq!(slowest, ["t1", "t2", "t0"]);
    assert!(timed(&[]).slowest().is_empty());
}

#[test]
fn reads_the_recorded_report() {
    let r = parse(RECORDED).unwrap();
    assert_eq!(r.total, 112, "the list reporter printed 112 passed");
    assert_eq!(r.finished.len(), 112, "every test finished");
    assert!(r.finished.iter().all(|t| !t.name.is_empty()));
    assert!(r.finished.iter().all(|t| t.location.contains(".spec.ts:")));
    let slowest = r.slowest();
    assert_eq!(slowest.len(), 10);
    assert!(slowest.windows(2).all(|w| w[0].ms >= w[1].ms));
    assert_eq!(
        slowest[0].ms,
        r.finished.iter().map(|t| t.ms).max().unwrap()
    );
    assert!(r.e2e_ms > 0);
}

#[test]
fn durations_are_whole_milliseconds() {
    let specs = vec![
        spec(
            "a",
            "a.spec.ts",
            1,
            vec![json!({ "status": "passed", "startTime": T0, "duration": 75249.5 })],
        ),
        spec(
            "b",
            "a.spec.ts",
            2,
            vec![json!({ "status": "passed", "startTime": T0, "duration": 999.4 })],
        ),
    ];
    let r = parse(&report(
        [2, 0, 0, 0],
        1,
        vec![file_suite("a.spec.ts", specs, None)],
    ))
    .unwrap();
    let times: Vec<u64> = r.finished.iter().map(|t| t.ms).collect();
    assert_eq!(times, [75250, 999]);
}

#[test]
fn times_as_javascript_writes_them() {
    assert_eq!(parse_time("1970-01-01T00:00:00.000Z"), Some(0));
    assert_eq!(
        parse_time("2026-12-12T18:26:11.182Z"),
        Some(1_797_099_971_182)
    );
    assert_eq!(
        parse_time("2000-02-29T23:59:59.999Z"),
        Some(951_868_799_999)
    );
    assert_eq!(parse_time("1969-12-31T23:59:59.000Z"), Some(-1000));
    // Other numbers of fraction digits, or none.
    assert_eq!(parse_time("1970-01-01T00:00:01.5Z"), Some(1500));
    assert_eq!(parse_time("1970-01-01T00:00:01.123456Z"), Some(1123));
    assert_eq!(parse_time("1970-01-01T00:00:01Z"), Some(1000));
}

#[test]
fn other_times_are_refused() {
    for text in [
        "",
        "2026-12-12",
        "2026-12-12T18:26:11.182",
        "2026-12-12 18:26:11.182Z",
        "2026-12-12T18:26:11.Z",
        "2026-12-12T18:26:11.1a2Z",
        "2026-13-12T18:26:11.182Z",
        "2026-12-12T24:00:00.000Z",
        "26-12-12T18:26:11.182Z",
        "2026-12-12T18:26:11:00.182Z",
        "+2026-12-12T18:26:11.182Z",
    ] {
        assert_eq!(parse_time(text), None, "{text}");
    }
}

#[test]
fn unreadable_reports_name_the_field() {
    assert!(parse("not json").unwrap_err().starts_with("not JSON"));
    assert!(parse("{}").unwrap_err().contains("stats.expected"));
    let no_suites =
        json!({ "stats": { "expected": 1, "unexpected": 0, "flaky": 0, "skipped": 0 } });
    assert!(
        parse(&no_suites.to_string())
            .unwrap_err()
            .starts_with("suites ")
    );
    let bad_time = spec(
        "a",
        "a.spec.ts",
        1,
        vec![result(Some("passed"), "yesterday", 1)],
    );
    let err = parse(&report(
        [1, 0, 0, 0],
        1,
        vec![file_suite("a.spec.ts", vec![bad_time], None)],
    ))
    .unwrap_err();
    assert!(
        err.starts_with("suites[0].specs[0].tests[0].results[0].startTime "),
        "{err}"
    );
    let no_line = json!({ "title": "a", "file": "a.spec.ts", "tests": [] });
    let err = parse(&report(
        [0, 0, 0, 0],
        1,
        vec![file_suite("a.spec.ts", vec![no_line], None)],
    ))
    .unwrap_err();
    assert!(err.starts_with("suites[0].specs[0].line "), "{err}");
    let bad_status = spec(
        "a",
        "a.spec.ts",
        1,
        vec![json!({ "status": 3, "startTime": T0, "duration": 1 })],
    );
    let err = parse(&report(
        [1, 0, 0, 0],
        1,
        vec![file_suite("a.spec.ts", vec![bad_status], None)],
    ))
    .unwrap_err();
    assert!(
        err.ends_with("results[0].status is missing or not what Playwright writes"),
        "{err}"
    );
}

// Output: stdout, the run summary and the warning.

fn linux_ci() -> Env {
    Env {
        github_actions: Some("true".to_string()),
        runner_os: Some("Linux".to_string()),
        os: "windows",
    }
}

fn local_windows() -> Env {
    Env {
        github_actions: None,
        runner_os: None,
        os: "windows",
    }
}

/// Three finished tests (one with a `|` in its name), 4 tests in all, 2m05s of e2e.
fn small() -> Report {
    Report {
        total: 4,
        finished: vec![
            Test {
                name: "quick".to_string(),
                location: "a.spec.ts:3".to_string(),
                ms: 999,
            },
            Test {
                name: "outer \u{203a} slow | odd".to_string(),
                location: "b.spec.ts:186".to_string(),
                ms: 31_800,
            },
            Test {
                name: "middle".to_string(),
                location: "a.spec.ts:40".to_string(),
                ms: 75_250,
            },
        ],
        e2e_ms: 125_999,
    }
}

#[test]
fn stdout_when_complete() {
    let out = render(&small(), true, &local_windows());
    assert_eq!(
        out.stdout,
        [
            "e2e report: 4 tests, 2m05s (budget 4m00s), slowest 3:",
            "  75.3s  a.spec.ts:40  middle",
            "  31.8s  b.spec.ts:186  outer \u{203a} slow | odd",
            "  1.0s  a.spec.ts:3  quick",
        ]
    );
    assert_eq!(out.warning, None);
}

#[test]
fn test_time_rounds_on_integer_ms() {
    assert_eq!(test_time(31_800), "31.8s");
    assert_eq!(test_time(75_250), "75.3s");
    assert_eq!(test_time(75_249), "75.2s");
    assert_eq!(test_time(999), "1.0s");
    assert_eq!(test_time(61_000), "61.0s");
    assert_eq!(test_time(0), "0.0s");
}

#[test]
fn e2e_time_format() {
    assert_eq!(e2e_time(125_999), "2m05s");
    assert_eq!(e2e_time(240_000), "4m00s");
    assert_eq!(e2e_time(45_000), "0m45s");
    assert_eq!(e2e_time(0), "0m00s");
}

/// Sets the status of the only result of the spec titled `title`, wherever it is.
fn set_status(suites: &mut Value, title: &str, status: &str) -> bool {
    for suite in suites.as_array_mut().unwrap() {
        for spec in suite["specs"].as_array_mut().unwrap() {
            if spec["title"] == title {
                spec["tests"][0]["results"][0]["status"] = json!(status);
                return true;
            }
        }
        if suite.get("suites").is_some() && set_status(&mut suite["suites"], title, status) {
            return true;
        }
    }
    false
}

#[test]
fn stdout_when_incomplete() {
    let recorded = parse(RECORDED).unwrap();
    let slowest: Vec<Test> = recorded.slowest().into_iter().cloned().collect();
    // The slowest test is interrupted (not finished), the second slowest failed (finished).
    let mut value: Value = serde_json::from_str(RECORDED).unwrap();
    assert!(set_status(
        &mut value["suites"],
        &slowest[0].name,
        "interrupted"
    ));
    assert!(set_status(&mut value["suites"], &slowest[1].name, "failed"));
    let report = parse(&value.to_string()).unwrap();
    let out = render(&report, false, &linux_ci());
    assert_eq!(
        out.stdout[0],
        "e2e report: incomplete (some tests failed), 111 of 112 finished, slowest 10 of them:"
    );
    let listed: Vec<String> = report
        .slowest()
        .iter()
        .map(|t| format!("  {}  {}  {}", test_time(t.ms), t.location, t.name))
        .collect();
    assert_eq!(out.stdout[1..], listed[..]);
    assert_eq!(listed.len(), 10);
    assert!(
        !out.stdout
            .iter()
            .any(|l| l.ends_with(&format!("  {}", slowest[0].name)))
    );
    assert!(out.stdout[1].ends_with(&format!("  {}", slowest[1].name)));
    assert_eq!(out.warning, None, "no budget when incomplete");
}

const SMALL_COMPLETE: &str = "
### e2e：最慢的 3 個測試（Linux）

4 個測試，e2e 本身 2m05s（預算 4m00s）

| # | 時間 | 測試 | 位置 |
| ---: | ---: | :--- | :--- |
| 1 | 75.3s | middle | a.spec.ts:40 |
| 2 | 31.8s | outer \u{203a} slow \\| odd | b.spec.ts:186 |
| 3 | 1.0s | quick | a.spec.ts:3 |

";

const SMALL_INCOMPLETE: &str = "
### e2e：最慢的 3 個測試（windows）

有測試失敗，4 個裡跑完 3 個，只列跑完的

| # | 時間 | 測試 | 位置 |
| ---: | ---: | :--- | :--- |
| 1 | 75.3s | middle | a.spec.ts:40 |
| 2 | 31.8s | outer \u{203a} slow \\| odd | b.spec.ts:186 |
| 3 | 1.0s | quick | a.spec.ts:3 |

";

#[test]
fn summary_appends_markdown() {
    let complete = render(&small(), true, &linux_ci()).markdown;
    let incomplete = render(&small(), false, &local_windows()).markdown;
    assert_eq!(complete, SMALL_COMPLETE);
    assert_eq!(incomplete, SMALL_INCOMPLETE);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("summary.md");
    std::fs::write(&path, "existing\n").unwrap();
    assert_eq!(write_summary(&complete, Some(&path)), Ok(true));
    assert_eq!(write_summary(&incomplete, Some(&path)), Ok(true));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        format!("existing\n{SMALL_COMPLETE}{SMALL_INCOMPLETE}")
    );
}

#[test]
fn summary_title_takes_runner_os_first() {
    let env = Env {
        github_actions: None,
        runner_os: Some("macOS".to_string()),
        os: "linux",
    };
    assert!(
        render(&small(), true, &env)
            .markdown
            .starts_with("\n### e2e：最慢的 3 個測試（macOS）\n")
    );
}

#[test]
fn no_summary_without_a_path() {
    assert_eq!(write_summary(SMALL_COMPLETE, None), Ok(false));
}

#[test]
fn a_summary_that_cannot_be_written_is_one_line() {
    let dir = tempfile::tempdir().unwrap();
    let report = dir.path().join("e2e-report.json");
    std::fs::write(&report, RECORDED).unwrap();
    // A folder cannot be opened as the summary file.
    let lines = lines(&report, true, &local_windows(), Some(dir.path()));
    assert_eq!(lines.len(), 12, "{lines:?}");
    assert!(lines[0].starts_with("e2e report: 112 tests, "));
    assert!(
        lines[11].starts_with("e2e report: cannot write the step summary: "),
        "{lines:?}"
    );
}

#[test]
fn warning_only_when_all_hold() {
    let over = Report {
        e2e_ms: 252_000,
        ..small()
    };
    let warning = "::warning title=e2e over budget::Linux e2e took 4m12s, budget 4m00s";
    assert_eq!(
        render(&over, true, &linux_ci()).warning.as_deref(),
        Some(warning)
    );
    // RUNNER_OS unset: std::env::consts::OS decides.
    let linux_without_runner_os = Env {
        runner_os: None,
        os: "linux",
        ..linux_ci()
    };
    assert_eq!(
        render(&over, true, &linux_without_runner_os)
            .warning
            .as_deref(),
        Some(warning)
    );

    // Each condition taken away in turn.
    let not_actions = Env {
        github_actions: None,
        ..linux_ci()
    };
    let not_true = Env {
        github_actions: Some("false".to_string()),
        ..linux_ci()
    };
    let not_linux = Env {
        runner_os: Some("Windows".to_string()),
        os: "linux",
        ..linux_ci()
    };
    let not_linux_without_runner_os = Env {
        runner_os: None,
        os: "windows",
        ..linux_ci()
    };
    for env in [
        not_actions,
        not_true,
        not_linux,
        not_linux_without_runner_os,
    ] {
        assert_eq!(render(&over, true, &env).warning, None, "{env:?}");
    }
    assert_eq!(
        render(&over, false, &linux_ci()).warning,
        None,
        "incomplete"
    );
    let under = Report {
        e2e_ms: 200_000,
        ..small()
    };
    assert_eq!(render(&under, true, &linux_ci()).warning, None, "under");
    let exactly = Report {
        e2e_ms: 240_000,
        ..small()
    };
    assert_eq!(
        render(&exactly, true, &linux_ci()).warning,
        None,
        "exactly the budget"
    );
    let just_over = Report {
        e2e_ms: 240_001,
        ..small()
    };
    assert_eq!(
        render(&just_over, true, &linux_ci()).warning.as_deref(),
        Some("::warning title=e2e over budget::Linux e2e took 4m00s, budget 4m00s")
    );
}

#[test]
fn the_warning_comes_last_on_a_line_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let report = dir.path().join("e2e-report.json");
    std::fs::write(&report, RECORDED).unwrap();
    let summary = dir.path().join("summary.md");
    // The recorded run (one Windows run with 2 workers) took over 4 minutes.
    let expected = render(&parse(RECORDED).unwrap(), true, &linux_ci());
    assert!(expected.warning.is_some());
    let lines = lines(&report, true, &linux_ci(), Some(&summary));
    assert_eq!(lines.len(), 12, "{lines:?}");
    assert_eq!(lines[..11], expected.stdout[..]);
    assert_eq!(lines.get(11), expected.warning.as_ref());
    assert_eq!(
        std::fs::read_to_string(&summary).unwrap(),
        expected.markdown
    );
}

#[test]
fn no_report_prints_one_line() {
    let dir = tempfile::tempdir().unwrap();
    let summary = dir.path().join("summary.md");
    let missing = dir.path().join("e2e-report.json");
    for complete in [true, false] {
        assert_eq!(
            lines(&missing, complete, &linux_ci(), Some(&summary)),
            ["e2e report: no report"]
        );
    }
    assert!(!summary.exists(), "no summary");
}

#[test]
fn an_unreadable_report_prints_one_line() {
    let dir = tempfile::tempdir().unwrap();
    let summary = dir.path().join("summary.md");
    let report = dir.path().join("e2e-report.json");
    let prefix = format!("e2e report: cannot read {}: ", report.display());
    for (text, reason) in [("not json", "not JSON"), ("{}", "stats.expected ")] {
        std::fs::write(&report, text).unwrap();
        let lines = lines(&report, true, &linux_ci(), Some(&summary));
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].starts_with(&format!("{prefix}{reason}")),
            "{lines:?}"
        );
    }
    assert!(!summary.exists(), "no summary");
}
