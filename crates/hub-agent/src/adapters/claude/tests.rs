//! The Claude adapter's session reading, on temporary account and working folders.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;

use super::paths::{
    canonicalize_path, find_project_dir, read_session_file, sanitize_path, simple_hash,
};
use super::title::{LITE_READ_BUF_SIZE, head_and_tail, title_of};
use super::tool_title::tool_title;
use super::transcript::transcript_items;
use crate::session::Item;

const ID: &str = "0b5c1e1a-2f3d-4c5b-9a8e-7f6d5c4b3a21";

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// A new temporary folder, spelled as the driver will see it after realpath (CI's temporary
/// folder is an 8.3 short name, which realpath expands).
fn real_tempdir() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let real = PathBuf::from(canonicalize_path(dir.path()));
    (dir, real)
}

/// `projects/<encoded cwd>` of `account`, encoded from the realpath of `cwd`.
fn project_dir(account: &Path, cwd: &Path) -> PathBuf {
    account
        .join("projects")
        .join(sanitize_path(&canonicalize_path(cwd)))
}

#[test]
fn encodes_like_claude() {
    assert_eq!(
        sanitize_path(r"D:\wc-cheng\Desktop\alweice\alweice-hub"),
        "D--wc-cheng-Desktop-alweice-alweice-hub"
    );
    assert_eq!(sanitize_path(r"C:\Users\alway"), "C--Users-alway");
    assert_eq!(sanitize_path("/home/u/my repo"), "-home-u-my-repo");
}

#[test]
fn encodes_non_ascii_per_character() {
    // uv run --no-project --with claude-agent-sdk==0.2.190 python -I -c "from claude_agent_sdk._internal import sessions as s; print(s._sanitize_path('/home/u/專案/café 🚀'))"
    assert_eq!(sanitize_path("/home/u/專案/café 🚀"), "-home-u----caf---");
}

#[test]
fn long_paths_are_cut_and_hashed() {
    // uv run --no-project --with claude-agent-sdk==0.2.190 python -I -c "from claude_agent_sdk._internal import sessions as s; print(s._sanitize_path('/home/u/' + 'a' * 100 + '/' + 'b' * 100 + '/繁體'))"
    let long = format!("/home/u/{}/{}/繁體", "a".repeat(100), "b".repeat(100));
    let expected = format!(
        "-home-u-{}-{}-rg7z8y",
        "a".repeat(100),
        "b".repeat(200 - 8 - 100 - 1)
    );
    assert_eq!(sanitize_path(&long), expected);

    // uv run --no-project --with claude-agent-sdk==0.2.190 python -I -c "from claude_agent_sdk._internal import sessions as s; print(s._sanitize_path('/srv/' + 'z' * 300))"
    let long = format!("/srv/{}", "z".repeat(300));
    assert_eq!(
        sanitize_path(&long),
        format!("-srv-{}-o5kvrb", "z".repeat(195))
    );

    // Exactly 200 is not cut.
    let edge = "q".repeat(200);
    assert_eq!(sanitize_path(&edge), edge);

    // uv run --no-project --with claude-agent-sdk==0.2.190 python -I -c "from claude_agent_sdk._internal import sessions as s; print([s._simple_hash(x) for x in ['', 'a', 'hello world', '繁體🚀', 'zzzzzzzzzzzzzzzz']])"
    // (the last one is negative as a 32-bit int, so it checks `abs`)
    let hashes: Vec<String> = ["", "a", "hello world", "繁體🚀", "zzzzzzzzzzzzzzzz"]
        .iter()
        .map(|s| simple_hash(s))
        .collect();
    assert_eq!(hashes, ["0", "2p", "to5x38", "jatrh", "8fc8ow"]);
}

#[test]
fn finds_the_project_folder() {
    let (_a, account) = real_tempdir();
    let (_w, work) = real_tempdir();
    let cwd = canonicalize_path(&work);

    // A missing folder keeps its missing part as written, after the realpath of the part that
    // exists (Python's non-strict `os.path.realpath`).
    let missing = work.join("missing").join("sub");
    assert_eq!(canonicalize_path(&missing), missing.to_string_lossy());

    // Short path, no folder.
    assert_eq!(find_project_dir(&account, &cwd), None);

    // Short path, exact folder.
    let exact = account.join("projects").join(sanitize_path(&cwd));
    fs::create_dir_all(&exact).unwrap();
    assert_eq!(find_project_dir(&account, &cwd), Some(exact.clone()));

    // A short path whose folder is missing does not use the prefix search.
    let other = format!("{cwd}x");
    fs::create_dir_all(
        account
            .join("projects")
            .join(format!("{}-zz", sanitize_path(&other))),
    )
    .unwrap();
    assert_eq!(find_project_dir(&account, &other), None);

    // Long path: the exact name (with this hash) is missing, a folder with the same first 200
    // characters and another hash is found.
    let long = format!("/srv/{}", "y".repeat(300));
    let sanitized = sanitize_path(&long);
    assert_eq!(find_project_dir(&account, &long), None);
    let written = account
        .join("projects")
        .join(format!("{}-otherhash", &sanitized[..200]));
    fs::create_dir_all(&written).unwrap();
    assert_eq!(find_project_dir(&account, &long), Some(written));

    // Long path whose exact name exists: that one.
    let exact_long = account.join("projects").join(&sanitized);
    fs::create_dir_all(&exact_long).unwrap();
    assert_eq!(find_project_dir(&account, &long), Some(exact_long));
}

#[test]
fn reads_the_session_file_with_fallback() {
    let (_a, account) = real_tempdir();
    let (_w, work) = real_tempdir();

    // Nothing at all, not even `projects/`.
    assert_eq!(read_session_file(&account, &work, ID), None);

    // In the project folder of the working folder.
    let exact = project_dir(&account, &work).join(format!("{ID}.jsonl"));
    write(&exact, "{\"a\":1}\n");
    let modified = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_765_180_800);
    fs::File::options()
        .write(true)
        .open(&exact)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let found = read_session_file(&account, &work, ID).unwrap();
    assert_eq!(found.path, exact);
    assert_eq!(found.content, "{\"a\":1}\n");
    assert_eq!(found.modified, Some(1_765_180_800));

    // Not there, but in another project folder.
    fs::remove_file(&exact).unwrap();
    let elsewhere = account
        .join("projects")
        .join("-somewhere-else")
        .join(format!("{ID}.jsonl"));
    write(&elsewhere, "{\"b\":2}\n");
    let found = read_session_file(&account, &work, ID).unwrap();
    assert_eq!(found.path, elsewhere);
    assert_eq!(found.content, "{\"b\":2}\n");

    // An empty file counts as missing, like the SDK.
    fs::write(&elsewhere, "").unwrap();
    assert_eq!(read_session_file(&account, &work, ID), None);

    // Not a UUID: nothing is looked up, even when such a file exists.
    write(&account.join("projects").join("x.jsonl"), "{}\n");
    write(&account.join("x.jsonl"), "{}\n");
    for bad in ["../x", "x", "", "../../x", &format!("{ID}/../x")] {
        assert_eq!(read_session_file(&account, &work, bad), None, "{bad}");
    }
}

#[test]
fn a_differently_cased_path_finds_the_folder() {
    if !cfg!(windows) {
        // Linux paths are case-sensitive: a differently cased path is another folder.
        return;
    }
    let (_a, account) = real_tempdir();
    let (_w, work) = real_tempdir();
    // A working folder whose encoded name is longer than 200 characters (so it is cut and
    // hashed), while the path itself stays under 240.
    let base_len = work.to_string_lossy().chars().count();
    assert!(base_len < 200, "temporary folder too long: {base_len}");
    let long = work.join("Deep".repeat((225 - base_len) / 4));
    fs::create_dir_all(&long).unwrap();
    let on_disk = canonicalize_path(&long);
    assert!(sanitize_path(&on_disk).len() > 200);
    assert!(on_disk.chars().count() <= 240);

    let file = account
        .join("projects")
        .join(sanitize_path(&on_disk))
        .join(format!("{ID}.jsonl"));
    write(&file, "{}\n");

    let upper = PathBuf::from(on_disk.to_uppercase());
    assert_ne!(upper.to_string_lossy(), on_disk);
    let found = read_session_file(&account, &upper, ID).unwrap();
    assert_eq!(found.path, file);
}

#[test]
fn tool_titles_follow_the_table() {
    let cases = [
        (
            "Bash",
            json!({"command": "cargo test", "description": "x"}),
            "Run cargo test",
        ),
        (
            "PowerShell",
            json!({"command": "Get-ChildItem"}),
            "Run Get-ChildItem",
        ),
        (
            "Read",
            json!({"file_path": "src/main.rs", "limit": 5}),
            "Read src/main.rs",
        ),
        (
            "Write",
            json!({"file_path": "a.txt", "content": "zzz"}),
            "Write a.txt",
        ),
        (
            "Edit",
            json!({"file_path": "b.rs", "new_string": "n", "old_string": "o"}),
            "Edit b.rs",
        ),
        (
            "NotebookEdit",
            json!({"notebook_path": "n.ipynb", "cell_id": "c1"}),
            "NotebookEdit n.ipynb",
        ),
        (
            "Grep",
            json!({"pattern": "fn main", "path": "src"}),
            "Search fn main",
        ),
        ("Glob", json!({"pattern": "**/*.rs"}), "Search **/*.rs"),
        (
            "WebFetch",
            json!({"url": "https://example.com/", "prompt": "p"}),
            "Fetch https://example.com/",
        ),
        (
            "WebSearch",
            json!({"query": "rust serde"}),
            "Search web rust serde",
        ),
        (
            "Task",
            json!({"description": "Find the bug", "prompt": "long"}),
            "Find the bug",
        ),
        (
            "Agent",
            json!({"description": "Review", "subagent_type": "x"}),
            "Review",
        ),
        // Any other tool: the string value whose key comes first alphabetically. The keys are
        // written out of order on purpose (`zeta` before `alpha`), and numbers are not strings.
        (
            "TodoWrite",
            json!({"zeta": "last", "alpha": "first", "aaa": 3}),
            "TodoWrite first",
        ),
        (
            "mcp__x__y",
            json!({"b": "two", "a": ["no"]}),
            "mcp__x__y two",
        ),
        // No string value at all.
        ("ExitPlanMode", json!({"n": 1, "list": []}), "ExitPlanMode"),
        ("Odd", json!(null), "Odd"),
        // The known field is missing: the rule for any other tool.
        ("Read", json!({"offset": 1, "pages": "1-3"}), "Read 1-3"),
        ("Task", json!({"prompt": "do it"}), "Task do it"),
        ("Bash", json!({}), "Bash"),
    ];
    for (name, input, expected) in cases {
        assert_eq!(tool_title(name, &input), expected, "{name} {input}");
    }
}

#[test]
fn tool_title_values_are_first_line_80_chars() {
    // First line only, without a trailing `\r`.
    assert_eq!(
        tool_title("Bash", &json!({"command": "ls -la\r\necho hi"})),
        "Run ls -la"
    );
    // At most 80 characters (not bytes), no ellipsis.
    let long = "字".repeat(100);
    assert_eq!(
        tool_title("Grep", &json!({ "pattern": long })),
        format!("Search {}", "字".repeat(80))
    );
    assert_eq!(
        tool_title("Other", &json!({ "a": "x".repeat(81) })),
        format!("Other {}", "x".repeat(80))
    );
    // Empty once cut: as if the field were not there.
    assert_eq!(
        tool_title(
            "Bash",
            &json!({"command": "\nls", "description": "List files"})
        ),
        "Bash List files"
    );
    assert_eq!(tool_title("Bash", &json!({"command": "\r\nls"})), "Bash");
    assert_eq!(tool_title("Task", &json!({"description": ""})), "Task");
    assert_eq!(
        tool_title("Other", &json!({"a": "", "b": "\nx", "c": "kept\nnot"})),
        "Other kept"
    );
}

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/claude")
        .join(name);
    fs::read_to_string(path).unwrap()
}

fn user(text: &str) -> Item {
    Item::User {
        text: text.to_string(),
    }
}

fn assistant(text: &str, message_id: &str) -> Item {
    Item::Assistant {
        text: text.to_string(),
        message_id: Some(message_id.to_string()),
    }
}

fn tool(title: &str, ok: Option<bool>, id: &str) -> Item {
    Item::Tool {
        title: title.to_string(),
        ok,
        tool_call_id: Some(id.to_string()),
    }
}

#[test]
fn history_maps_records_to_items() {
    // Cut from a real session (claude 2.1.328) and de-identified: a slash command with its
    // caveat (`isMeta`) and its output (a `system` row), attachments, thinking, one
    // `message.id` split over several rows, rows holding only `tool_result`, skill text sent
    // as `isMeta` rows, a failed tool (`is_error: true`), `[Request interrupted by user for
    // tool use]`, `last-prompt` and `ai-title` rows.
    assert_eq!(
        transcript_items(&fixture("mapping.jsonl")),
        [
            user("User says 1"),
            tool("Skill args value", Some(true), "toolu_fx01"),
            tool("Run echo fixture", Some(true), "toolu_fx02"),
            tool("Run echo fixture", Some(true), "toolu_fx03"),
            assistant("Assistant says 1", "msg_fx04"),
            tool("Skill args value", Some(true), "toolu_fx04"),
            tool("Run echo fixture", Some(false), "toolu_fx05"),
            user("User says 4"),
            tool("Run echo fixture", Some(true), "toolu_fx06"),
            tool("Run echo fixture", Some(true), "toolu_fx07"),
            tool("Run echo fixture", Some(true), "toolu_fx08"),
            assistant("Assistant says 2", "msg_fx09"),
        ]
    );

    // Real (claude 2.1.325), de-identified: a prompt with an image (the text is kept), then
    // an `isMeta` row.
    assert_eq!(
        transcript_items(&fixture("image.jsonl")),
        [
            user("User says 1"),
            tool("Run echo fixture", Some(true), "toolu_fx01"),
            tool("Run echo fixture", Some(true), "toolu_fx02"),
            assistant("Assistant says 1", "msg_fx03"),
        ]
    );

    // Real, de-identified: a slash command whose output is a user row
    // (`<local-command-stdout>`); nothing of it is the user's words.
    assert_eq!(transcript_items(&fixture("local_command.jsonl")), []);

    // Real, de-identified: the session ended before the tool answered.
    assert_eq!(
        transcript_items(&fixture("unanswered.jsonl")),
        [
            user("User says 1"),
            tool("Run echo fixture", None, "toolu_fx01"),
        ]
    );

    // Handwritten (no real sample): `redacted_thinking`, sub-agent rows (`isSidechain`) on the
    // chain and as a later chain of their own, a `teamName` row, the text of one `message.id`
    // over two rows, and a line that is not JSON.
    assert_eq!(
        transcript_items(&fixture("handwritten.jsonl")),
        [
            user("Hello"),
            assistant("Hi", "msg_hw1"),
            user("Bye"),
            assistant("Done for now", "msg_hw3"),
        ]
    );

    // A compaction summary (`isCompactSummary`) is not shown (more in
    // `history_keeps_everything_before_a_compaction`).
    let compact = fixture("compact.jsonl");
    assert!(compact.contains("\"isCompactSummary\":true"));
    assert!(!format!("{:?}", transcript_items(&compact)).contains("compact summary"));
}

#[test]
fn history_keeps_everything_before_a_compaction() {
    // Cut from a real session (the first prompt and answers before a compaction, the
    // `compact_boundary`, the summary, the next prompt and answer) and de-identified.
    let items = transcript_items(&fixture("compact.jsonl"));
    assert_eq!(
        items,
        [
            user("User says 1"),
            assistant("Assistant says 1", "msg_fx01"),
            assistant("Assistant says 2", "msg_fx02"),
            user("User says 2"),
            assistant("Assistant says 3", "msg_fx03"),
        ]
    );
    let text = format!("{items:?}");
    assert!(!text.contains("compact summary"), "{text}");
}

#[test]
fn history_follows_the_chain_sdk_picks() {
    // Real (claude 2.1.328), de-identified: the user rewound and replaced their first prompt
    // ("User says 1") with another ("User says 2"); both hang from the same parent.
    let items = transcript_items(&fixture("branch.jsonl"));
    assert_eq!(
        items,
        [
            user("User says 2"),
            assistant("Assistant says 1", "msg_fx01"),
            tool("Run echo fixture", Some(true), "toolu_fx01"),
            tool("Run echo fixture", Some(true), "toolu_fx02"),
            assistant("Assistant says 2", "msg_fx03"),
        ]
    );
    assert!(!items.contains(&user("User says 1")));
}

#[test]
fn history_recovers_parallel_tool_results() {
    // Real (claude 2.1.32x), de-identified: two parallel `Read` calls of one response
    // (`msg_fx01`); the next turn continues from the first call's result, so the second call
    // and its result are off the `parentUuid` walk and only the SDK's recovery puts them back.
    assert_eq!(
        transcript_items(&fixture("parallel.jsonl")),
        [
            user("User says 1"),
            tool("Read src/fixture.rs", Some(true), "toolu_fx01"),
            tool("Read src/fixture.rs", Some(true), "toolu_fx02"),
            tool("Run echo fixture", Some(true), "toolu_fx03"),
            assistant("Assistant says 1", "msg_fx03"),
        ]
    );
}

#[test]
fn user_text_blocks_are_skipped_one_by_one() {
    let row = |uuid: &str, parent: Option<&str>, content: serde_json::Value| {
        json!({"type": "user", "uuid": uuid, "parentUuid": parent, "message": {"role": "user", "content": content}})
            .to_string()
    };
    let content = [
        row(
            "00000000-0000-4000-8000-000000000001",
            None,
            json!([
                {"type": "text", "text": "first"},
                {"type": "text", "text": "<local-command-stdout>x</local-command-stdout>"},
                {"type": "text", "text": "second"},
            ]),
        ),
        row(
            "00000000-0000-4000-8000-000000000002",
            Some("00000000-0000-4000-8000-000000000001"),
            json!([
                {"type": "text", "text": "<command-name>/clear</command-name>"},
                {"type": "text", "text": "\n[Request interrupted by user]"},
            ]),
        ),
        row(
            "00000000-0000-4000-8000-000000000003",
            Some("00000000-0000-4000-8000-000000000002"),
            json!([
                {"type": "text", "text": "  <ide_opened_file>\na.rs\n</ide_opened_file>\n"},
                {"type": "text", "text": "<ide_selection>x</ide_selection> and more"},
                {"type": "text", "text": "<session-start-hook>"},
                {"type": "text", "text": "  "},
            ]),
        ),
    ]
    .join("\n");
    assert_eq!(
        transcript_items(&content),
        [
            user("first\nsecond"),
            // The `ide_*` alternatives are anchored at the end too: text after the closing
            // tag makes it the user's words.
            user("<ide_selection>x</ide_selection> and more"),
        ]
    );
}

/// One JSONL line.
fn line(value: serde_json::Value) -> String {
    format!("{value}\n")
}

#[test]
fn title_follows_the_order() {
    let custom = |t: &str| line(json!({"type": "custom-title", "customTitle": t}));
    let ai = |t: &str| line(json!({"type": "ai-title", "aiTitle": t}));
    let prompt = |t: &str| line(json!({"type": "user", "message": {"content": t}}));
    let last_prompt = |t: &str| line(json!({"type": "last-prompt", "lastPrompt": t}));
    let summary = |t: &str| line(json!({"type": "summary", "summary": t}));

    // customTitle: the last one in the tail, before anything in the head.
    let head = format!("{}{}{}", prompt("hi"), custom("head 1"), custom("head 2"));
    let tail = format!("{}{}{}", custom("tail 1"), custom("tail 2"), ai("ai"));
    assert_eq!(title_of(&head, &tail).as_deref(), Some("tail 2"));
    // Not in the tail: the last one in the head.
    assert_eq!(title_of(&head, &ai("ai")).as_deref(), Some("head 2"));
    // An empty value counts as none (the tail's last is empty: the head's is used).
    assert_eq!(title_of(&head, &custom("")).as_deref(), Some("head 2"));
    // aiTitle next, the same way.
    let head = format!("{}{}", prompt("hi"), ai("head ai"));
    assert_eq!(title_of(&head, &ai("tail ai")).as_deref(), Some("tail ai"));
    assert_eq!(
        title_of(&head, &last_prompt("lp")).as_deref(),
        Some("head ai")
    );
    // Then the first prompt, from the head only, before lastPrompt and summary.
    let tail = format!("{}{}", last_prompt("lp"), summary("sum"));
    assert_eq!(
        title_of(&prompt("first words"), &tail).as_deref(),
        Some("first words")
    );
    assert_eq!(title_of("", &prompt("only in the tail")), None);
    // Then the last lastPrompt in the tail, then the last summary.
    let tail = format!(
        "{}{}{}",
        last_prompt("lp 1"),
        last_prompt("lp 2"),
        summary("sum")
    );
    assert_eq!(title_of("", &tail).as_deref(), Some("lp 2"));
    assert_eq!(
        title_of(&last_prompt("lp in head"), &summary("sum")).as_deref(),
        Some("sum")
    );
    assert_eq!(
        title_of("", &format!("{}{}", summary("a"), summary("b"))).as_deref(),
        Some("b")
    );
    // Nothing at all.
    assert_eq!(title_of("", ""), None);
    assert_eq!(title_of(&summary(""), &summary("")), None);

    // Escapes are undone; both spellings of a key are searched, the second one last, as the
    // SDK does:
    // uv run --no-project --with claude-agent-sdk==0.2.190 python -I -c "from claude_agent_sdk._internal import sessions as s; print(s._extract_last_json_string_field('{\"customTitle\":\"a\"} {\"customTitle\": \"b\"} {\"customTitle\":\"c\\\\\"d\"}', 'customTitle'))"
    // prints b.
    let spaced = r#"{"customTitle":"a"} {"customTitle": "b"} {"customTitle":"c\"d"}"#;
    assert_eq!(title_of(spaced, "").as_deref(), Some("b"));
    assert_eq!(
        title_of(r#"{"customTitle":"say \"hi\"\u00e9"}"#, "").as_deref(),
        Some("say \"hi\"é")
    );

    // The first prompt as the SDK picks it: commands, `isMeta` rows, tool results and records
    // written in the user's place are skipped, newlines become spaces, the ends are stripped.
    // (Expected values from `_extract_first_prompt_from_head` of the same lines.)
    let head = [
        prompt("<command-name>/init</command-name>"),
        line(json!({"type": "user", "isMeta": true, "message": {"content": "meta"}})),
        line(json!({"type": "user", "message": {"content": [{"type": "tool_result", "content": "x"}]}})),
        line(json!({"type": "user", "message": {"content": [
            {"type": "text", "text": "<ide_opened_file>a</ide_opened_file>"},
            {"type": "text", "text": "  Fix the\nbug  "},
        ]}})),
    ]
    .concat();
    assert_eq!(title_of(&head, "").as_deref(), Some("Fix the bug"));
    // Only a command: its name.
    assert_eq!(
        title_of(&prompt("<command-name>/init</command-name>"), "").as_deref(),
        Some("/init")
    );
    // Longer than 200 characters: cut, trailing space stripped, `…` added.
    let long = "word ".repeat(60);
    let expected = format!("{}\u{2026}", "word ".repeat(40).trim_end());
    assert_eq!(
        title_of(&prompt(&long), "").as_deref(),
        Some(expected.as_str())
    );

    // Only the first and last 64 KiB are searched: a customTitle in the middle of a file
    // longer than 128 KiB is not found.
    let filler = line(json!({"type": "progress", "data": "x".repeat(1000)}));
    let mut content = prompt("the first prompt");
    while content.len() < LITE_READ_BUF_SIZE + 1000 {
        content.push_str(&filler);
    }
    content.push_str(&custom("hidden in the middle"));
    while content.len() < 3 * LITE_READ_BUF_SIZE {
        content.push_str(&filler);
    }
    let (head, tail) = head_and_tail(content.as_bytes());
    assert!(!head.contains("hidden") && !tail.contains("hidden"));
    assert_eq!(title_of(&head, &tail).as_deref(), Some("the first prompt"));
    // Moved into the last 64 KiB, it is found.
    content.push_str(&custom("near the end"));
    let (head, tail) = head_and_tail(content.as_bytes());
    assert_eq!(title_of(&head, &tail).as_deref(), Some("near the end"));
}

#[test]
fn title_head_and_tail_are_cut_by_bytes() {
    // A file of 64 KiB or less is its own tail.
    let (head, tail) = head_and_tail(b"{}\n");
    assert_eq!((head.as_str(), tail.as_str()), ("{}\n", "{}\n"));
    // The cut falls inside a 3-byte character: lossy decoding, nothing read more or less.
    let mut bytes = vec![b'a'; LITE_READ_BUF_SIZE - 1];
    bytes.extend("é字".as_bytes());
    bytes.extend(vec![b'b'; LITE_READ_BUF_SIZE]);
    let (head, tail) = head_and_tail(&bytes);
    assert!(head.ends_with('\u{FFFD}'), "{}", &head[head.len() - 8..]);
    assert_eq!(tail, "b".repeat(LITE_READ_BUF_SIZE));
}
