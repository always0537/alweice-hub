use serde_json::json;

use super::*;

/// The fence of a code block and what is in it, read as Markdown does: it ends at the first line
/// that is a fence at least as long.
fn block(markdown: &str) -> (&str, String) {
    let (first, rest) = markdown.split_once('\n').unwrap();
    let fence = first.strip_suffix("json").unwrap();
    let ends = |line: &&str| {
        let line = line.trim();
        line.len() >= fence.len() && line.chars().all(|c| c == '`')
    };
    let lines: Vec<&str> = rest.lines().take_while(|line| !ends(line)).collect();
    (fence, lines.join("\n"))
}

#[test]
fn the_question_shows_everything() {
    let long = "x".repeat(100 * 1024);
    for (text, fence) in [
        ("plain", "```"),
        ("a `word`", "```"),
        ("```\n# Title\n```", "````"),
        ("`````", "``````"),
        ("</details> **bold** [a](b)\n\n---\n", "```"),
        (long.as_str(), "```"),
    ] {
        let args = json!({ "key": "A-1", "fields": [{ "text": text }, null] });
        let shown = shown_args(&args);
        let (used, inside) = block(&shown);
        assert_eq!(used, fence);
        let read: Value = serde_json::from_str(&inside).unwrap();
        assert_eq!(read, args);
        assert!(shown.ends_with(&format!("\n}}\n{fence}")));
    }
    assert_eq!(shown_args(&json!({})), "```json\n{}\n```");
}
