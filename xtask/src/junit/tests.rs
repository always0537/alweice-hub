use super::*;

/// Recorded with cargo-nextest 0.9.154; each file says how.
const PASSED: &str = include_str!("../../testdata/nextest-junit/passed.xml");
const FAILED: &str = include_str!("../../testdata/nextest-junit/failed.xml");
const TIMEOUT: &str = include_str!("../../testdata/nextest-junit/timeout.xml");
const SKIPPED: &str = include_str!("../../testdata/nextest-junit/skipped.xml");

fn case(name: &str, ms: u64, outcome: Outcome) -> TestCase {
    TestCase {
        binary: "sample".into(),
        name: format!("tests::{name}"),
        ms,
        outcome,
    }
}

fn one(testcase: &str) -> Result<TestCase, String> {
    let mut cases = parse(&format!(
        "<testsuites><testsuite>{testcase}</testsuite></testsuites>"
    ))?;
    assert_eq!(cases.len(), 1);
    Ok(cases.remove(0))
}

#[test]
fn reads_the_recorded_samples() {
    use Outcome::*;
    let samples = [
        (PASSED, vec![case("passes", 114, Passed)], [1, 0, 0]),
        (
            FAILED,
            vec![case("fails", 331, Failed), case("passes", 336, Passed)],
            [1, 1, 0],
        ),
        (
            TIMEOUT,
            vec![case("passes", 463, Passed), case("hangs", 2064, Failed)],
            [1, 1, 0],
        ),
        (
            SKIPPED,
            vec![case("ignored", 0, Skipped), case("passes", 421, Passed)],
            [1, 0, 1],
        ),
    ];
    for (xml, expected, [passed, failed, skipped]) in samples {
        let cases = parse(xml).unwrap();
        assert_eq!(cases, expected);
        assert_eq!(
            counts(&cases),
            Counts {
                passed,
                failed,
                skipped
            }
        );
    }
}

#[test]
fn outcome_rules() {
    for (child, expected) in [
        ("", Outcome::Passed),
        ("<system-out>failure</system-out>", Outcome::Passed),
        ("<failure/>", Outcome::Failed),
        ("<error/>", Outcome::Failed),
        ("<skipped/>", Outcome::Skipped),
    ] {
        let got = one(&format!(
            r#"<testcase classname="a::b" name="c" time="1.2345">{child}</testcase>"#
        ))
        .unwrap();
        assert_eq!((got.outcome, got.ms), (expected, 1235), "{child}");
    }
    let skipped = one(r#"<testcase classname="a" name="c"><skipped/></testcase>"#).unwrap();
    assert_eq!(skipped.ms, 0);
}

#[test]
fn bad_reports() {
    let not_xml = parse("error: could not compile").unwrap_err();
    assert!(not_xml.starts_with("not XML: "), "{not_xml}");
    for (testcase, error) in [
        (
            r#"<testcase classname="a" time="1"/>"#,
            "testcase[0].name is missing",
        ),
        (
            r#"<testcase name="b" time="1"/>"#,
            "testcase[0].classname is missing",
        ),
        (
            r#"<testcase classname="a" name="b"/>"#,
            "testcase[0].time is missing",
        ),
        (
            r#"<testcase classname="a" name="b" time="soon"/>"#,
            "testcase[0].time is not a number",
        ),
        (
            r#"<testcase classname="a" name="b" time="NaN"/>"#,
            "testcase[0].time is not a number",
        ),
    ] {
        assert_eq!(one(testcase), Err(error.to_string()));
    }
}
