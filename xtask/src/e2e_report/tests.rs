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
