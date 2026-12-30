pub const SLOWEST: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Test {
    pub name: String,
    pub location: String,
    pub ms: u64,
}

pub fn slowest(tests: &[Test]) -> Vec<&Test> {
    let mut tests: Vec<&Test> = tests.iter().collect();
    tests.sort_by_key(|t| std::cmp::Reverse(t.ms));
    tests.truncate(SLOWEST);
    tests
}

pub fn stdout_lines(slowest: &[&Test]) -> Vec<String> {
    slowest
        .iter()
        .map(|t| format!("  {}  {}  {}", test_time(t.ms), t.location, t.name))
        .collect()
}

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

/// Rounded on whole milliseconds: floating point would make 75,250 ms `75.2s`, not `75.3s`.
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
