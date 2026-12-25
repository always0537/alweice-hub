//! Reads the JUnit report cargo-nextest writes (`target/nextest/<profile>/junit.xml`): each
//! test's name, time and outcome. The counts on `<testsuite>` and in nextest's summary line are
//! not used; they count other things (tests filtered out, time-outs on their own).

use roxmltree::{Document, Node};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    /// Also a test that timed out: nextest writes `<failure type="test timeout"/>`.
    Failed,
    Skipped,
}

#[derive(Debug, PartialEq, Eq)]
pub struct TestCase {
    /// nextest's binary id: `hub-core` (unit tests), `hub-core::machines_update` (a file in
    /// `tests/`).
    pub binary: String,
    pub name: String,
    pub ms: u64,
    pub outcome: Outcome,
}

/// Every `<testcase>`, in the report's order; the error names the field that cannot be read.
pub fn parse(xml: &str) -> Result<Vec<TestCase>, String> {
    let doc = Document::parse(xml).map_err(|e| format!("not XML: {e}"))?;
    doc.descendants()
        .filter(|n| n.has_tag_name("testcase"))
        .enumerate()
        .map(|(i, node)| test_case(i, node))
        .collect()
}

fn test_case(index: usize, node: Node) -> Result<TestCase, String> {
    let required = |field: &str| {
        node.attribute(field)
            .map(str::to_string)
            .ok_or_else(|| format!("testcase[{index}].{field} is missing"))
    };
    let outcome = outcome(node);
    Ok(TestCase {
        binary: required("classname")?,
        name: required("name")?,
        ms: match node.attribute("time") {
            Some(time) => {
                millis(time).ok_or_else(|| format!("testcase[{index}].time is not a number"))?
            }
            // It did not run.
            None if outcome == Outcome::Skipped => 0,
            None => return Err(format!("testcase[{index}].time is missing")),
        },
        outcome,
    })
}

fn outcome(node: Node) -> Outcome {
    let has = |tag: &str| node.children().any(|child| child.has_tag_name(tag));
    if has("failure") || has("error") {
        Outcome::Failed
    } else if has("skipped") {
        Outcome::Skipped
    } else {
        Outcome::Passed
    }
}

fn millis(seconds: &str) -> Option<u64> {
    let seconds: f64 = seconds.parse().ok()?;
    // `parse` also takes "NaN" and "inf".
    (seconds.is_finite() && seconds >= 0.0).then(|| (seconds * 1000.0).round() as u64)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    pub passed: u64,
    pub failed: u64,
    pub skipped: u64,
}

pub fn counts(cases: &[TestCase]) -> Counts {
    let mut counts = Counts::default();
    for case in cases {
        match case.outcome {
            Outcome::Passed => counts.passed += 1,
            Outcome::Failed => counts.failed += 1,
            Outcome::Skipped => counts.skipped += 1,
        }
    }
    counts
}

#[cfg(test)]
mod tests;
