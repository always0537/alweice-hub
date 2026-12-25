//! The list of the slowest tests that the reports of a test run show, on stdout and in the GitHub
//! Actions run summary.

/// How many of the slowest tests a report lists.
pub const SLOWEST: usize = 10;

/// A test that finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Test {
    pub name: String,
    /// Where the test is, as its report names it.
    pub location: String,
    pub ms: u64,
}

/// The [`SLOWEST`] tests that took longest (all of them when there are fewer), longest first;
/// tests of the same time stay in the order given.
pub fn slowest(tests: &[Test]) -> Vec<&Test> {
    let mut tests: Vec<&Test> = tests.iter().collect();
    // A stable sort keeps the order given among equal times.
    tests.sort_by_key(|t| std::cmp::Reverse(t.ms));
    tests.truncate(SLOWEST);
    tests
}

/// The stdout line of each test.
pub fn stdout_lines(slowest: &[&Test]) -> Vec<String> {
    slowest
        .iter()
        .map(|t| format!("  {}  {}  {}", test_time(t.ms), t.location, t.name))
        .collect()
}

/// The Markdown table of the tests, header included.
pub fn markdown_table(slowest: &[&Test]) -> String {
    let mut table = "| # | 時間 | 測試 | 位置 |\n| ---: | ---: | :--- | :--- |\n".to_string();
    for (i, t) in slowest.iter().enumerate() {
        table.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            i + 1,
            test_time(t.ms),
            cell(&t.name),
            cell(&t.location)
        ));
    }
    table
}

/// A test's time in seconds with one decimal, rounded on whole milliseconds (75,250 ms is
/// `75.3s`; floating point would make it `75.2s`).
pub fn test_time(ms: u64) -> String {
    let tenths = (ms + 50) / 100;
    format!("{}.{}s", tenths / 10, tenths % 10)
}

/// Text for a Markdown table cell: a `|` would end the cell.
fn cell(text: &str) -> String {
    text.replace('|', "\\|")
}

#[cfg(test)]
mod tests;
