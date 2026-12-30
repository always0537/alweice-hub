//! The Claude adapter's session reading, on temporary account and working folders.

use std::fs;
use std::path::{Path, PathBuf};

use hub_agent_base::adapters::project_files::Edited;
use hub_agent_base::adapters::testing::{
    AFTER_BUSY_MAIL, BUSY_MAIL, IDLE_MAIL, NOT_TEAM_CALLS, assert_team_card, mail_prompt,
    picture_id, picture_line, read_mid_turn, team_calls, team_prompts, user_items,
};
use hub_agent_base::plugins::ProjectProblem;
use hub_agent_base::session::{
    AgentCtx, DriverError, ExistingSession, Item, MAX_INPUT_BYTES, MAX_NEW_TEXT_BYTES,
    MAX_OUTPUT_BYTES, PictureCall, PictureShown, Renamed, SessionDriver, SessionEvent, TodoEntry,
    TodoOp, TodoStatus, ToolDiff, ToolKind, ToolPicture, ToolTodos, Trigger, fold, input_json,
};
use hub_agent_base::{AgentEnv, AgentKind};
use serde_json::json;

use super::Claude;
use super::paths::{
    canonicalize_path, find_project_dir, read_session_file, sanitize_path, simple_hash,
};
use super::title::{LITE_READ_BUF_SIZE, head_and_tail, title_of};
use super::tool_details::{tool_call_event, tool_result_event};
use super::tool_title::tool_title;
use super::transcript::transcript_items;

const ID: &str = "0b5c1e1a-2f3d-4c5b-9a8e-7f6d5c4b3a21";

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// A new temporary folder, spelled as the driver will see it after realpath (CI's temporary
/// folder is an 8.3 short name, which realpath expands).
pub(super) fn real_tempdir() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let real = PathBuf::from(canonicalize_path(dir.path()));
    (dir, real)
}

/// `projects/<encoded cwd>` of `account`, encoded from the realpath of `cwd`.
pub(super) fn project_dir(account: &Path, cwd: &Path) -> PathBuf {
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

#[tokio::test]
async fn a_differently_cased_path_finds_the_folder() {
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

    // `list_existing` finds the folder too (the file's cwd is the on-disk spelling).
    let home = account.parent().unwrap();
    write(
        &file,
        &line(
            json!({"type": "user", "uuid": "00000000-0000-4000-8000-000000000001",
            "parentUuid": null, "cwd": on_disk, "message": {"role": "user", "content": "long"}}),
        ),
    );
    let env = env(home);
    let ctx = AgentCtx {
        env: &env,
        dir: Some(&account),
    };
    let listed = driver().list_existing(ctx, &upper).await.unwrap();
    let ids: Vec<&str> = listed.iter().map(|s| s.agent_session_id.as_str()).collect();
    assert_eq!(ids, [ID]);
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

pub(super) fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/claude")
        .join(name);
    fs::read_to_string(path).unwrap()
}

fn user(text: &str) -> Item {
    Item::User {
        text: text.to_string(),
        sent: true,
        mid_turn: false,
        pictures: Vec::new(),
        mail: None,
        notes: Vec::new(),
    }
}

fn assistant(text: &str, message_id: &str) -> Item {
    Item::Assistant {
        text: text.to_string(),
        message_id: Some(message_id.to_string()),
    }
}

/// A compaction that succeeded.
fn compaction(trigger: Trigger) -> Item {
    Item::Compaction {
        trigger,
        state: None,
    }
}

/// `items` as short labels: `user:<text>`, `assistant:<text>`, `tool`, and
/// `compaction:<trigger>` for one that succeeded (`compaction:<trigger>:<state>` else).
fn labels(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .map(|item| match item {
            Item::User {
                text,
                mid_turn: true,
                ..
            } => format!("mid_turn:{text}"),
            Item::User { text, .. } => format!("user:{text}"),
            Item::Assistant { text, .. } => format!("assistant:{text}"),
            Item::Tool { .. } => "tool".to_string(),
            Item::Compaction {
                trigger,
                state: None,
            } => format!("compaction:{trigger:?}"),
            Item::Compaction { trigger, state } => format!("compaction:{trigger:?}:{state:?}"),
            other => format!("{other:?}"),
        })
        .collect()
}

fn tool(title: &str, ok: Option<bool>, id: &str) -> Item {
    Item::plain_tool(title, ok, Some(id.to_string()))
}

/// `items` with every tool item's details (kind, target, input, output, diff) left out, for the
/// tests of what items a record makes; the details have tests of their own.
fn plain(items: Vec<Item>) -> Vec<Item> {
    items
        .into_iter()
        .map(|item| match item {
            Item::Tool {
                title,
                ok,
                tool_call_id,
                ..
            } => Item::plain_tool(title, ok, tool_call_id),
            other => other,
        })
        .collect()
}

#[test]
fn history_maps_records_to_items() {
    // Cut from a real session (claude 2.1.328) and de-identified: a slash command with its
    // caveat (`isMeta`) and its output (a `system` row), attachments, thinking, one
    // `message.id` split over several rows, rows holding only `tool_result`, skill text sent
    // as `isMeta` rows, a failed tool (`is_error: true`), `[Request interrupted by user for
    // tool use]`, `last-prompt` and `ai-title` rows.
    assert_eq!(
        plain(transcript_items(&fixture("mapping.jsonl"))),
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
        plain(transcript_items(&fixture("image.jsonl"))),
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
        plain(transcript_items(&fixture("unanswered.jsonl"))),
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
fn history_has_no_thinking() {
    // Thinking is seen only while a turn runs (PRD-12 decision 22): neither a thinking block
    // with text nor `redacted_thinking` makes an item.
    for (name, block) in [
        ("image.jsonl", "\"thinking\":\"Fixture thinking\""),
        ("handwritten.jsonl", "\"redacted_thinking\""),
    ] {
        let content = fixture(name);
        assert!(content.contains(block), "{name}");
        let items = transcript_items(&content);
        assert!(!items.is_empty(), "{name}");
        assert!(
            items
                .iter()
                .all(|item| !matches!(item, Item::Thinking { .. })),
            "{name}: {items:?}"
        );
    }
}

#[test]
fn history_keeps_everything_before_a_compaction() {
    // Cut from a real session (the first prompt and answers before a compaction, the
    // `compact_boundary`, the summary, the next prompt and answer) and de-identified. Since
    // PRD-21 the boundary is a compaction item; its trigger is `auto`.
    let items = transcript_items(&fixture("compact.jsonl"));
    assert_eq!(
        items,
        [
            user("User says 1"),
            assistant("Assistant says 1", "msg_fx01"),
            assistant("Assistant says 2", "msg_fx02"),
            compaction(Trigger::Auto),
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
    let items = plain(transcript_items(&fixture("branch.jsonl")));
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
        plain(transcript_items(&fixture("parallel.jsonl"))),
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
pub(super) fn line(value: serde_json::Value) -> String {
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

fn env(home: &Path) -> AgentEnv {
    AgentEnv {
        home: home.to_path_buf(),
        search_path: None,
    }
}

fn driver() -> &'static dyn SessionDriver {
    (&super::Claude as &dyn AgentKind).sessions()
}

/// A fixture with `__CWD__` replaced by `cwd` (as a JSON string's content) and `__SESSION__`
/// by `id`.
pub(super) fn fixture_in(name: &str, cwd: &str, id: &str) -> String {
    let quoted = serde_json::to_string(cwd).unwrap();
    fixture(name)
        .replace("__CWD__", &quoted[1..quoted.len() - 1])
        .replace("__SESSION__", id)
}

fn set_mtime(path: &Path, secs: u64) {
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

/// Writes `<account>/projects/<encoded cwd>/<id>.jsonl`.
pub(super) fn session_file(account: &Path, cwd: &Path, id: &str, content: &str) -> PathBuf {
    let path = project_dir(account, cwd).join(format!("{id}.jsonl"));
    write(&path, content);
    path
}

const ID2: &str = "1c6d2f2b-3e4f-4d6c-8b9f-8e7d6c5b4a32";
const ID3: &str = "2d7e3a3c-4f5a-4e7d-9cab-9f8e7d6c5b43";

fn sorted(mut list: Vec<ExistingSession>) -> Vec<ExistingSession> {
    list.sort_by(|a, b| a.agent_session_id.cmp(&b.agent_session_id));
    list
}

#[tokio::test]
async fn history_returns_title_and_mtime() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    let account = home.join(".claude");
    let content = format!(
        "{}{}",
        fixture_in("compact.jsonl", &work.to_string_lossy(), ID),
        line(json!({"type": "custom-title", "customTitle": "Renamed", "sessionId": ID}))
    );
    let path = session_file(&account, &work, ID, &content);
    set_mtime(&path, 1_765_180_800);

    let ctx = AgentCtx {
        env: &env(&home),
        dir: None,
    };
    let transcript = driver().history(ctx, ID, &work).await.unwrap();
    let (head, tail) = head_and_tail(content.as_bytes());
    assert_eq!(transcript.title, title_of(&head, &tail));
    assert_eq!(transcript.title.as_deref(), Some("Renamed"));
    assert!(transcript.title_by_user);
    assert_eq!(transcript.updated_at, Some(1_765_180_800));
    assert_eq!(transcript.items, transcript_items(&content));
    assert_eq!(transcript.items.first(), Some(&user("User says 1")));
}

#[tokio::test]
async fn history_title_by_user_follows_custom_title() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    let account = home.join(".claude");
    let ctx = AgentCtx {
        env: &env(&home),
        dir: None,
    };
    let prompt = line(json!({"type": "user", "sessionId": ID, "cwd": work,
                             "message": {"role": "user", "content": "First prompt"}}));
    let meta = line(
        json!({"type": "user", "sessionId": ID, "cwd": work, "isMeta": true,
                           "message": {"role": "user", "content": "meta"}}),
    );
    let cases = [
        (
            format!(
                "{prompt}{}{}",
                line(json!({"type": "ai-title", "aiTitle": "A", "sessionId": ID})),
                line(json!({"type": "custom-title", "customTitle": "C", "sessionId": ID}))
            ),
            Some("C"),
            true,
        ),
        (
            format!(
                "{prompt}{}",
                line(json!({"type": "ai-title", "aiTitle": "A", "sessionId": ID}))
            ),
            Some("A"),
            false,
        ),
        (prompt.clone(), Some("First prompt"), false),
        (
            format!(
                "{meta}{}",
                line(json!({"type": "last-prompt", "lastPrompt": "Last", "sessionId": ID}))
            ),
            Some("Last"),
            false,
        ),
        (
            format!(
                "{meta}{}",
                line(json!({"type": "summary", "summary": "Sum", "leafUuid": "u1"}))
            ),
            Some("Sum"),
            false,
        ),
        (meta.clone(), None, false),
    ];
    for (content, title, by_user) in cases {
        session_file(&account, &work, ID, &content);
        let transcript = driver().history(ctx, ID, &work).await.unwrap();
        assert_eq!(transcript.title.as_deref(), title, "{content}");
        assert_eq!(transcript.title_by_user, by_user, "{content}");
    }
}

#[tokio::test]
async fn missing_history_is_history_missing() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    let ctx = AgentCtx {
        env: &env(&home),
        dir: None,
    };
    assert_eq!(
        driver().history(ctx, ID, &work).await,
        Err(DriverError::HistoryMissing)
    );
    // Even with such a file next to where `../x` would point.
    session_file(&home.join(".claude"), &work, "x", "{}\n");
    for bad in ["../x", "x", "not-a-uuid"] {
        assert_eq!(
            driver().history(ctx, bad, &work).await,
            Err(DriverError::HistoryMissing),
            "{bad}"
        );
    }
}

/// Every file under `dir`, with its content, sorted by path.
fn files_under(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(next) = todo.pop() {
        for entry in fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                todo.push(path);
            } else {
                let content = fs::read(&path).unwrap();
                out.push((path, content));
            }
        }
    }
    out.sort();
    out
}

/// Renames session `id` of `work` in the default account of `home`.
async fn rename_in(
    home: &Path,
    work: &Path,
    id: &str,
    title: &str,
) -> Result<Renamed, DriverError> {
    let env = env(home);
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    driver().rename(ctx, id, work, title).await
}

#[tokio::test]
async fn rename_appends_one_custom_title_line() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    let content = fixture_in("compact.jsonl", &work.to_string_lossy(), ID);
    assert!(content.ends_with('\n'));
    let path = session_file(&home.join(".claude"), &work, ID, &content);

    assert_eq!(
        rename_in(&home, &work, ID, "PRD-30 調查").await,
        Ok(Renamed::Done)
    );
    let mut want = content.into_bytes();
    want.extend_from_slice(
        format!(
            "{{\"type\":\"custom-title\",\"customTitle\":\"PRD-30 調查\",\"sessionId\":\"{ID}\"}}\n"
        )
        .as_bytes(),
    );
    assert_eq!(fs::read(&path).unwrap(), want);
}

#[tokio::test]
async fn rename_adds_a_line_break_first() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    let content = line(json!({"type": "user", "sessionId": ID, "cwd": work,
                               "message": {"role": "user", "content": "First prompt"}}));
    let cut = content.trim_end_matches('\n');
    let path = session_file(&home.join(".claude"), &work, ID, cut);

    assert_eq!(rename_in(&home, &work, ID, "N").await, Ok(Renamed::Done));
    let want = format!(
        "{cut}\n{{\"type\":\"custom-title\",\"customTitle\":\"N\",\"sessionId\":\"{ID}\"}}\n"
    );
    assert_eq!(fs::read(&path).unwrap(), want.into_bytes());
}

#[tokio::test]
async fn rename_escapes_the_name_and_reads_back() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    let content = line(json!({"type": "user", "sessionId": ID, "cwd": work,
                               "message": {"role": "user", "content": "First prompt"}}));
    let path = session_file(&home.join(".claude"), &work, ID, &content);
    let name = r#"say "hi" \ {x} 🚀"#;

    assert_eq!(rename_in(&home, &work, ID, name).await, Ok(Renamed::Done));
    let written = fs::read_to_string(&path).unwrap();
    let added = written.strip_prefix(&content).unwrap();
    assert_eq!(added.matches('\n').count(), 1);
    let parsed: serde_json::Value = serde_json::from_str(added.trim_end_matches('\n')).unwrap();
    assert_eq!(parsed["customTitle"], name);
    assert_eq!(parsed["type"], "custom-title");
    assert_eq!(parsed["sessionId"], ID);

    let env = env(&home);
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    let transcript = driver().history(ctx, ID, &work).await.unwrap();
    assert_eq!(transcript.title.as_deref(), Some(name));
    assert!(transcript.title_by_user);
}

#[tokio::test]
async fn rename_needs_a_uuid() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    let account = home.join(".claude");
    session_file(&account, &work, ID, "{}\n");
    // Files where each bad id would point.
    session_file(&account, &work, "x", "{}\n");
    session_file(&account, &work, "not-a-uuid", "{}\n");
    write(&account.join("projects").join("x.jsonl"), "{}\n");
    let before = (files_under(&home), files_under(&work));

    for bad in ["../x", "x", "not-a-uuid"] {
        assert_eq!(
            rename_in(&home, &work, bad, "N").await,
            Err(DriverError::HistoryMissing),
            "{bad}"
        );
    }
    assert_eq!((files_under(&home), files_under(&work)), before);
}

#[tokio::test]
async fn rename_without_a_record_is_history_missing() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();

    // Nothing at all.
    assert_eq!(
        rename_in(&home, &work, ID, "N").await,
        Err(DriverError::HistoryMissing)
    );
    assert!(files_under(&home).is_empty());

    // Only an empty file.
    let path = session_file(&home.join(".claude"), &work, ID, "");
    let before = files_under(&home);
    assert_eq!(
        rename_in(&home, &work, ID, "N").await,
        Err(DriverError::HistoryMissing)
    );
    assert_eq!(fs::metadata(&path).unwrap().len(), 0);
    assert_eq!(files_under(&home), before);
}

#[tokio::test]
async fn rename_finds_the_file_where_history_does() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    let content = line(json!({"type": "user", "sessionId": ID, "cwd": work,
                               "message": {"role": "user", "content": "First prompt"}}));
    let elsewhere = home
        .join(".claude")
        .join("projects")
        .join("-somewhere-else")
        .join(format!("{ID}.jsonl"));
    write(&elsewhere, &content);
    // The project folder of `work` exists, without the file.
    fs::create_dir_all(project_dir(&home.join(".claude"), &work)).unwrap();

    assert_eq!(rename_in(&home, &work, ID, "N").await, Ok(Renamed::Done));
    let written = fs::read_to_string(&elsewhere).unwrap();
    assert!(written.starts_with(&content));
    assert!(written.ends_with(&format!("\"customTitle\":\"N\",\"sessionId\":\"{ID}\"}}\n")));
    assert_eq!(
        fs::read_dir(project_dir(&home.join(".claude"), &work))
            .unwrap()
            .count(),
        0
    );

    let env = env(&home);
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    let transcript = driver().history(ctx, ID, &work).await.unwrap();
    assert_eq!(transcript.title.as_deref(), Some("N"));
    assert!(transcript.title_by_user);
}

#[tokio::test]
async fn rename_that_cannot_write_is_io() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    let content = line(json!({"type": "user", "sessionId": ID, "cwd": work,
                               "message": {"role": "user", "content": "First prompt"}}));
    let path = session_file(&home.join(".claude"), &work, ID, &content);
    let writable = fs::metadata(&path).unwrap().permissions();
    let mut read_only = writable.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&path, read_only).unwrap();
    // Put back before the folder is removed: Windows cannot remove a read-only file.
    let restore = || fs::set_permissions(&path, writable.clone()).unwrap();

    if fs::OpenOptions::new().append(true).open(&path).is_ok() {
        restore();
        eprintln!("a read-only file can be written here (running as root?): skipped");
        return;
    }
    let result = rename_in(&home, &work, ID, "N").await;
    let after = fs::read_to_string(&path).unwrap();
    restore();
    let Err(err @ DriverError::Io(_)) = result else {
        panic!("not an Io error: {result:?}");
    };
    assert!(
        err.to_string()
            .starts_with("couldn't write the agent's record: "),
        "{err}"
    );
    assert_eq!(after, content);
}

#[tokio::test]
async fn history_sees_lines_added_later() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    let account = home.join(".claude");
    let content = fixture_in("unanswered.jsonl", &work.to_string_lossy(), ID);
    let path = session_file(&account, &work, ID, &content);
    set_mtime(&path, 1_765_180_800);
    let ctx = AgentCtx {
        env: &env(&home),
        dir: None,
    };
    let first = driver().history(ctx, ID, &work).await.unwrap();
    assert_eq!(first.updated_at, Some(1_765_180_800));

    // The last entry of the conversation, which the added lines continue from.
    let last_uuid = content
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v["type"] == "assistant")
        .unwrap()["uuid"]
        .as_str()
        .unwrap()
        .to_string();
    let added = format!(
        "{}{}",
        line(
            json!({"type": "user", "uuid": "00000000-0000-4000-8000-0000000000b1",
            "parentUuid": last_uuid, "message": {"role": "user", "content": "One more thing"}})
        ),
        line(
            json!({"type": "assistant", "uuid": "00000000-0000-4000-8000-0000000000b2",
            "parentUuid": "00000000-0000-4000-8000-0000000000b1",
            "message": {"id": "msg_added", "role": "assistant",
                "content": [{"type": "text", "text": "Sure"}]}})
        ),
    );
    let mut file = fs::File::options().append(true).open(&path).unwrap();
    std::io::Write::write_all(&mut file, added.as_bytes()).unwrap();
    drop(file);
    set_mtime(&path, 1_765_180_860);

    let second = driver().history(ctx, ID, &work).await.unwrap();
    assert_eq!(second.updated_at, Some(1_765_180_860));
    assert_eq!(second.items[..first.items.len()], first.items[..]);
    assert_eq!(
        second.items[first.items.len()..],
        [user("One more thing"), assistant("Sure", "msg_added")]
    );
}

#[tokio::test]
async fn history_needs_no_cli_or_sign_in() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    let account = home.join(".claude");
    session_file(
        &account,
        &work,
        ID,
        &fixture_in("handwritten.jsonl", &work.to_string_lossy(), ID),
    );
    // No CLI on PATH, no sign-in file anywhere.
    assert!(!account.join(".credentials.json").exists());
    assert!(!home.join(".claude.json").exists());
    let env = env(&home);
    assert!(env.search_path.is_none());
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    let transcript = driver().history(ctx, ID, &work).await.unwrap();
    assert_eq!(transcript.items.len(), 4);
    assert_eq!(transcript.title.as_deref(), Some("Hello"));
}

#[tokio::test]
async fn uses_the_account_folder() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    let other = home.join("account");
    let text = |t: &str| {
        line(
            json!({"type": "user", "uuid": "00000000-0000-4000-8000-000000000001",
            "parentUuid": null, "cwd": work, "message": {"role": "user", "content": t}}),
        )
    };
    session_file(&other, &work, ID, &text("in the other account"));
    session_file(
        &home.join(".claude"),
        &work,
        ID,
        &text("in the default account"),
    );
    let env = env(&home);

    let ctx = AgentCtx {
        env: &env,
        dir: Some(&other),
    };
    let items = driver().history(ctx, ID, &work).await.unwrap().items;
    assert_eq!(items, [user("in the other account")]);
    let listed = driver().list_existing(ctx, &work).await.unwrap();
    assert_eq!(listed[0].title, "in the other account");

    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    let items = driver().history(ctx, ID, &work).await.unwrap().items;
    assert_eq!(items, [user("in the default account")]);
    let listed = driver().list_existing(ctx, &work).await.unwrap();
    assert_eq!(listed[0].title, "in the default account");
}

#[tokio::test]
async fn lists_only_sessions_of_that_folder() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    let account = home.join(".claude");
    // `a-b` and `a/b` under the same folder encode to the same name.
    let same = work.join("a-b");
    let collides = work.join("a").join("b");
    fs::create_dir_all(&same).unwrap();
    fs::create_dir_all(&collides).unwrap();
    assert_eq!(
        sanitize_path(&canonicalize_path(&same)),
        sanitize_path(&canonicalize_path(&collides))
    );
    let same = PathBuf::from(canonicalize_path(&same));
    let collides = canonicalize_path(&collides);
    // Only the letter case and a trailing separator differ.
    let sep = std::path::MAIN_SEPARATOR;
    let recased = format!("{}{sep}", same.to_string_lossy().to_uppercase());

    let prompt = |cwd: &str, t: &str| {
        line(
            json!({"type": "user", "uuid": "00000000-0000-4000-8000-000000000001",
            "parentUuid": null, "cwd": cwd, "message": {"role": "user", "content": t}}),
        )
    };
    let same_str = same.to_string_lossy().into_owned();
    session_file(&account, &same, ID, &prompt(&same_str, "same folder"));
    session_file(&account, &same, ID2, &prompt(&collides, "colliding folder"));
    session_file(&account, &same, ID3, &prompt(&recased, "recased folder"));
    // A sub-agent's file and a file that is not `.jsonl` are not sessions.
    let project = project_dir(&account, &same);
    write(
        &project.join(ID).join("subagents").join("agent-1.jsonl"),
        &prompt(&same_str, "sub-agent"),
    );
    write(
        &project.join(format!("{ID2}.json")),
        &prompt(&same_str, "not jsonl"),
    );
    write(
        &project.join(format!("{ID2}.jsonl.bak")),
        &prompt(&same_str, "not jsonl"),
    );

    let ctx = AgentCtx {
        env: &env(&home),
        dir: None,
    };
    let listed = sorted(driver().list_existing(ctx, &same).await.unwrap());
    let titles: Vec<&str> = listed.iter().map(|s| s.title.as_str()).collect();
    if cfg!(windows) {
        // Windows paths ignore case: the recased folder is the same folder.
        assert_eq!(titles, ["same folder", "recased folder"]);
    } else {
        assert_eq!(titles, ["same folder"]);
    }
}

#[tokio::test]
async fn listed_sessions_have_title_and_mtime() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    let account = home.join(".claude");
    let content = fixture_in("mapping.jsonl", &work.to_string_lossy(), ID);
    let path = session_file(&account, &work, ID, &content);
    set_mtime(&path, 1_765_180_800);
    // No title at all: skipped, as the SDK skips sessions with no summary.
    session_file(
        &account,
        &work,
        ID2,
        &line(
            json!({"type": "assistant", "uuid": "00000000-0000-4000-8000-000000000001",
            "cwd": work, "message": {"id": "m", "content": [{"type": "text", "text": "x"}]}}),
        ),
    );
    // An empty file: skipped.
    session_file(&account, &work, ID3, "");

    let ctx = AgentCtx {
        env: &env(&home),
        dir: None,
    };
    let listed = driver().list_existing(ctx, &work).await.unwrap();
    let (head, tail) = head_and_tail(content.as_bytes());
    assert_eq!(
        listed,
        [ExistingSession {
            agent_session_id: ID.to_string(),
            title: title_of(&head, &tail).unwrap(),
            updated_at: Some(1_765_180_800),
        }]
    );
    // The fixture's last `ai-title` row is in the tail.
    assert_eq!(listed[0].title, "Fixture aiTitle");
}

#[tokio::test]
async fn unreadable_folders_list_nothing() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    let env = env(&home);
    // No account folder.
    let missing = home.join("no-such-account");
    let ctx = AgentCtx {
        env: &env,
        dir: Some(&missing),
    };
    assert_eq!(driver().list_existing(ctx, &work).await, Ok(vec![]));
    // An account folder without this project folder.
    fs::create_dir_all(home.join(".claude").join("projects").join("-other")).unwrap();
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    assert_eq!(driver().list_existing(ctx, &work).await, Ok(vec![]));
}

#[tokio::test]
async fn cwd_comes_from_the_first_64_kib() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    let (_o, other) = real_tempdir();
    let account = home.join(".claude");
    let prompt = |cwd: &Path| {
        line(
            json!({"type": "user", "uuid": "00000000-0000-4000-8000-000000000002",
            "parentUuid": null, "cwd": cwd, "message": {"role": "user", "content": "hi"}}),
        )
    };
    let filler = line(json!({"type": "progress", "data": "x".repeat(LITE_READ_BUF_SIZE)}));
    // The cwd is only after the first 64 KiB: not listed.
    session_file(&account, &work, ID, &format!("{filler}{}", prompt(&work)));
    // The first cwd is another folder: not listed, even with the right one after it.
    session_file(
        &account,
        &work,
        ID2,
        &format!("{}{}", prompt(&other), prompt(&work)),
    );
    // The first cwd is this folder.
    session_file(
        &account,
        &work,
        ID3,
        &format!("{}{}", prompt(&work), prompt(&other)),
    );
    let ctx = AgentCtx {
        env: &env(&home),
        dir: None,
    };
    let listed = driver().list_existing(ctx, &work).await.unwrap();
    let ids: Vec<&str> = listed.iter().map(|s| s.agent_session_id.as_str()).collect();
    assert_eq!(ids, [ID3]);
}

#[tokio::test]
async fn a_linked_folder_lists_sessions_written_with_the_realpath() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    let real = work.join("real");
    fs::create_dir_all(&real).unwrap();
    let link = work.join("link");
    // A symbolic link needs no privilege on Linux; on Windows it may (developer mode or an
    // administrator), and without one there is nothing to check.
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(&real, &link).is_ok();
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_dir(&real, &link).is_ok();
    if !made {
        return;
    }
    // Claude Code ran in the real folder (or `getcwd` resolved the link): the file holds the
    // realpath, and its project folder is named after it.
    let account = home.join(".claude");
    let real_str = canonicalize_path(&real);
    session_file(
        &account,
        &real,
        ID,
        &line(
            json!({"type": "user", "uuid": "00000000-0000-4000-8000-000000000001",
            "parentUuid": null, "cwd": real_str, "message": {"role": "user", "content": "hi"}}),
        ),
    );
    let ctx = AgentCtx {
        env: &env(&home),
        dir: None,
    };
    let listed = driver().list_existing(ctx, &link).await.unwrap();
    let ids: Vec<&str> = listed.iter().map(|s| s.agent_session_id.as_str()).collect();
    assert_eq!(ids, [ID]);
}

/// The kind, target, input, diff and `truncated` of the `tool_call` a `tool_use` makes.
type CallDetails = (
    Option<ToolKind>,
    Option<String>,
    Option<String>,
    Option<ToolDiff>,
    bool,
);

fn call_details(name: &str, input: serde_json::Value) -> CallDetails {
    match tool_call_event("t1", name, &input) {
        SessionEvent::ToolCall {
            tool_call_id,
            title,
            kind,
            target,
            input: input_text,
            diff,
            todos: _,
            picture,
            truncated,
        } => {
            assert_eq!(tool_call_id, "t1");
            assert_eq!(picture, None);
            assert_eq!(title, tool_title(name, &input));
            (kind, target, input_text, diff, truncated)
        }
        other => panic!("not a tool call: {other:?}"),
    }
}

#[test]
fn tool_kinds_and_targets() {
    let cases = [
        (
            "Bash",
            json!({"command": "cargo test"}),
            ToolKind::Execute,
            Some("cargo test"),
        ),
        (
            "PowerShell",
            json!({"command": "Get-ChildItem"}),
            ToolKind::Execute,
            Some("Get-ChildItem"),
        ),
        (
            "Read",
            json!({"file_path": "src/a.rs"}),
            ToolKind::Read,
            Some("src/a.rs"),
        ),
        (
            "Edit",
            json!({"file_path": "src/a.rs"}),
            ToolKind::Edit,
            Some("src/a.rs"),
        ),
        (
            "MultiEdit",
            json!({"file_path": "src/b.rs"}),
            ToolKind::Edit,
            Some("src/b.rs"),
        ),
        (
            "Write",
            json!({"file_path": "src/c.rs"}),
            ToolKind::Write,
            Some("src/c.rs"),
        ),
        (
            "NotebookEdit",
            json!({"notebook_path": "n.ipynb"}),
            ToolKind::Edit,
            Some("n.ipynb"),
        ),
        (
            "Grep",
            json!({"pattern": "fn main"}),
            ToolKind::Search,
            Some("fn main"),
        ),
        (
            "Glob",
            json!({"pattern": "**/*.rs"}),
            ToolKind::Search,
            Some("**/*.rs"),
        ),
        (
            "WebFetch",
            json!({"url": "https://example.com"}),
            ToolKind::Fetch,
            Some("https://example.com"),
        ),
        (
            "WebSearch",
            json!({"query": "rust serde"}),
            ToolKind::WebSearch,
            Some("rust serde"),
        ),
        (
            "Skill",
            json!({"skill": "review"}),
            ToolKind::Skill,
            Some("review"),
        ),
        (
            "Task",
            json!({"description": "Look around"}),
            ToolKind::Agent,
            Some("Look around"),
        ),
        (
            "Agent",
            json!({"description": "Dig in"}),
            ToolKind::Agent,
            Some("Dig in"),
        ),
        ("TodoWrite", json!({"todos": "x"}), ToolKind::Todos, None),
        ("TaskCreate", json!({"subject": "x"}), ToolKind::Todos, None),
        ("TaskUpdate", json!({"taskId": "1"}), ToolKind::Todos, None),
        ("TaskGet", json!({"taskId": "1"}), ToolKind::Todos, None),
        ("TaskList", json!({}), ToolKind::Todos, None),
        // Any other tool: the first string field, keys in alphabetical order.
        (
            "mcp__x__y",
            json!({"b": "x", "a": "y"}),
            ToolKind::Other,
            Some("y"),
        ),
        (
            "mcp__x__y",
            json!({"a": 1, "b": "", "c": "\nz", "d": "w"}),
            ToolKind::Other,
            Some("w"),
        ),
        // A missing field, an input that is not an object.
        (
            "Bash",
            json!({"description": "no command"}),
            ToolKind::Execute,
            None,
        ),
        ("Read", json!(null), ToolKind::Read, None),
        ("mcp__x__y", json!(null), ToolKind::Other, None),
    ];
    for (name, input, kind, target) in cases {
        let (got_kind, got_target, ..) = call_details(name, input.clone());
        assert_eq!(got_kind, Some(kind), "{name} {input}");
        assert_eq!(got_target.as_deref(), target, "{name} {input}");
    }

    // The first line, at most 200 characters, no ellipsis.
    let long = "é".repeat(201);
    let (_, target, ..) = call_details("Bash", json!({"command": long}));
    assert_eq!(target, Some("é".repeat(200)));
    let (_, target, ..) = call_details("Bash", json!({"command": "cargo build\r\ncargo test"}));
    assert_eq!(target.as_deref(), Some("cargo build"));
    let (_, target, ..) = call_details("Bash", json!({"command": "\ncargo test"}));
    assert_eq!(target, None);
}

#[test]
fn tool_diff_and_input() {
    let (_, _, input, diff, truncated) = call_details(
        "Edit",
        json!({"file_path": "src/a.rs", "old_string": "a", "new_string": "b", "replace_all": false}),
    );
    assert_eq!(input, None);
    assert_eq!(
        diff,
        Some(ToolDiff {
            path: "src/a.rs".into(),
            old_text: Some("a".into()),
            new_text: "b".into(),
        })
    );
    assert!(!truncated);

    let (_, _, input, diff, _) = call_details(
        "MultiEdit",
        json!({"file_path": "src/a.rs", "edits": [
            {"old_string": "a1", "new_string": "b1"},
            {"old_string": "a2\n", "new_string": "b2\n", "replace_all": true}
        ]}),
    );
    assert_eq!(input, None);
    assert_eq!(
        diff,
        Some(ToolDiff {
            path: "src/a.rs".into(),
            old_text: Some("a1\n\na2\n".into()),
            new_text: "b1\n\nb2\n".into(),
        })
    );

    let (_, _, input, diff, _) = call_details(
        "Write",
        json!({"file_path": "src/new.rs", "content": "fn main() {}\n"}),
    );
    assert_eq!(input, None);
    assert_eq!(
        diff,
        Some(ToolDiff {
            path: "src/new.rs".into(),
            old_text: None,
            new_text: "fn main() {}\n".into(),
        })
    );

    // No diff: the input's JSON, indented by 2, keys in alphabetical order.
    let (_, _, input, diff, _) = call_details(
        "Bash",
        json!({"command": "cargo test", "description": "Run the tests"}),
    );
    assert_eq!(diff, None);
    assert_eq!(
        input.as_deref(),
        Some("{\n  \"command\": \"cargo test\",\n  \"description\": \"Run the tests\"\n}")
    );
    // An Edit missing a field has no diff, so its input is sent.
    let (_, _, input, diff, _) = call_details("Edit", json!({"file_path": "a", "old_string": "x"}));
    assert_eq!(diff, None);
    assert!(input.unwrap().contains("old_string"));
    // No input at all.
    let (_, _, input, diff, _) = call_details("Bash", json!(null));
    assert_eq!((input, diff), (None, None));
}

fn result_details(block: serde_json::Value) -> (bool, Option<String>, bool) {
    match tool_result_event(&block, None, None).unwrap() {
        SessionEvent::ToolResult {
            tool_call_id,
            ok,
            output,
            diff,
            title,
            kind,
            target,
            todos,
            picture,
            truncated,
        } => {
            assert_eq!(tool_call_id, "t1");
            assert_eq!(
                (diff, title, kind, target, todos),
                (None, None, None, None, None)
            );
            assert_eq!(picture, None);
            (ok, output, truncated)
        }
        other => panic!("not a tool result: {other:?}"),
    }
}

#[test]
fn tool_output_from_results() {
    assert_eq!(
        result_details(json!({"type": "tool_result", "tool_use_id": "t1", "content": "done"})),
        (true, Some("done".into()), false)
    );
    assert_eq!(
        result_details(
            json!({"type": "tool_result", "tool_use_id": "t1", "content": [
                {"type": "text", "text": "one"},
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}},
                {"type": "text", "text": "two"}
            ]})
        ),
        (true, Some("one\ntwo".into()), false)
    );
    assert_eq!(
        result_details(json!({
            "type": "tool_result", "tool_use_id": "t1", "is_error": true,
            "content": "Exit code 1\nboom"
        })),
        (false, Some("Exit code 1\nboom".into()), false)
    );
    // Only an image, no content: no output.
    assert_eq!(
        result_details(
            json!({"type": "tool_result", "tool_use_id": "t1", "content": [
                {"type": "image", "source": {}}
            ]})
        ),
        (true, None, false)
    );
    assert_eq!(
        result_details(json!({"type": "tool_result", "tool_use_id": "t1"})),
        (true, None, false)
    );
    // Without an id there is no result.
    assert_eq!(
        tool_result_event(&json!({"type": "tool_result", "content": "x"}), None, None),
        None
    );
}

#[test]
fn tool_details_are_truncated() {
    let (ok, output, truncated) = result_details(
        json!({"type": "tool_result", "tool_use_id": "t1", "content": "o".repeat(40_000)}),
    );
    assert!(ok);
    assert!(output.unwrap().len() <= MAX_OUTPUT_BYTES);
    assert!(truncated);

    let big = "n".repeat(MAX_NEW_TEXT_BYTES + 1);
    let (_, _, _, diff, truncated) = call_details(
        "Edit",
        json!({"file_path": "a", "old_string": "o", "new_string": big}),
    );
    assert!(truncated);
    assert_eq!(diff.unwrap().new_text.len(), MAX_NEW_TEXT_BYTES);

    let (_, _, input, _, truncated) =
        call_details("Bash", json!({"command": "x".repeat(MAX_INPUT_BYTES)}));
    assert!(truncated);
    assert!(input.unwrap().len() <= MAX_INPUT_BYTES);
}

/// The tool item of the handwritten `Edit` (`edit.jsonl`, `live/turn_edit.jsonl`).
pub(super) fn edit_item() -> Item {
    Item::Tool {
        title: "Edit __CWD__/src/main.rs".into(),
        ok: Some(true),
        tool_call_id: Some("toolu_ed01".into()),
        kind: Some(ToolKind::Edit),
        target: Some("__CWD__/src/main.rs".into()),
        input: None,
        output: Some("The file __CWD__/src/main.rs has been updated successfully.".into()),
        diff: Some(ToolDiff {
            path: "__CWD__/src/main.rs".into(),
            old_text: Some("fn a() {}\n".into()),
            new_text: "fn b() {}\n".into(),
        }),
        todos: None,
        picture: None,
        truncated: false,
    }
}

#[test]
fn edit_history_has_details() {
    // Handwritten (no real sample): one `Edit` and its result.
    let items = transcript_items(&fixture("edit.jsonl"));
    assert_eq!(
        items,
        [
            user("Rename a to b in src/main.rs"),
            edit_item(),
            assistant("Renamed a to b.", "msg_ed2"),
        ]
    );
    // The same as folding the events of the record's blocks.
    let input = json!({"file_path": "__CWD__/src/main.rs", "old_string": "fn a() {}\n", "new_string": "fn b() {}\n", "replace_all": false});
    let block = json!({"tool_use_id": "toolu_ed01", "type": "tool_result", "content": "The file __CWD__/src/main.rs has been updated successfully.", "is_error": false});
    assert_eq!(
        fold(&[
            tool_call_event("toolu_ed01", "Edit", &input),
            tool_result_event(&block, None, None).unwrap()
        ]),
        [edit_item()]
    );
}

/// The `todos` of the `tool_call` a `tool_use` of `name` with `input` makes.
fn call_todos(name: &str, input: serde_json::Value) -> Option<ToolTodos> {
    match tool_call_event("t1", name, &input) {
        SessionEvent::ToolCall { todos, .. } => todos,
        other => panic!("not a tool call: {other:?}"),
    }
}

/// The `todos` of the `tool_result` of a plain result block of a call to `name`, with
/// `structured` beside it.
fn result_todos(name: Option<&str>, structured: Option<&serde_json::Value>) -> Option<ToolTodos> {
    let block = json!({"type": "tool_result", "tool_use_id": "t1", "content": "ok"});
    match tool_result_event(&block, name, structured) {
        Some(SessionEvent::ToolResult { todos, .. }) => todos,
        other => panic!("not a tool result: {other:?}"),
    }
}

fn entry(id: Option<&str>, text: Option<&str>, status: Option<TodoStatus>) -> TodoEntry {
    TodoEntry {
        id: id.map(str::to_string),
        text: text.map(str::to_string),
        status,
    }
}

#[test]
fn todos_from_todo_write() {
    assert_eq!(
        call_todos(
            "TodoWrite",
            json!({"todos": [
                {"content": "寫測試", "status": "in_progress", "activeForm": "x"},
                {"content": "跑", "status": "pending", "activeForm": "y"},
            ]})
        ),
        Some(ToolTodos {
            op: TodoOp::Replace,
            items: vec![
                entry(None, Some("寫測試"), Some(TodoStatus::InProgress)),
                entry(None, Some("跑"), Some(TodoStatus::Pending)),
            ],
        })
    );
    // An empty list replaces the list with nothing.
    assert_eq!(
        call_todos("TodoWrite", json!({"todos": []})),
        Some(ToolTodos {
            op: TodoOp::Replace,
            items: vec![],
        })
    );
    // Anything off: no todos at all.
    for input in [
        json!({}),
        json!(null),
        json!("todos"),
        json!({"todos": "x"}),
        json!({"todos": {"content": "a", "status": "pending"}}),
        json!({"todos": [{"content": "a", "status": "pending"}, {"status": "pending"}]}),
        json!({"todos": [{"content": 1, "status": "pending"}]}),
        json!({"todos": [{"content": "a", "status": "done"}]}),
        json!({"todos": [{"content": "a"}]}),
        json!({"todos": ["a"]}),
    ] {
        assert_eq!(call_todos("TodoWrite", input.clone()), None, "{input}");
    }
}

#[test]
fn todos_from_task_update() {
    let one = |op, item| {
        Some(ToolTodos {
            op,
            items: vec![item],
        })
    };
    assert_eq!(
        call_todos("TaskUpdate", json!({"taskId": "1", "status": "completed"})),
        one(
            TodoOp::Update,
            entry(Some("1"), None, Some(TodoStatus::Completed))
        )
    );
    assert_eq!(
        call_todos(
            "TaskUpdate",
            json!({"taskId": "1", "status": "in_progress"})
        ),
        one(
            TodoOp::Update,
            entry(Some("1"), None, Some(TodoStatus::InProgress))
        )
    );
    assert_eq!(
        call_todos(
            "TaskUpdate",
            json!({"taskId": "1", "status": "deleted", "subject": "x"})
        ),
        one(TodoOp::Remove, entry(Some("1"), None, None))
    );
    assert_eq!(
        call_todos("TaskUpdate", json!({"taskId": "1", "subject": "改名"})),
        one(TodoOp::Update, entry(Some("1"), Some("改名"), None))
    );
    assert_eq!(
        call_todos(
            "TaskUpdate",
            json!({"taskId": "2", "subject": "改名", "status": "pending", "description": "d"})
        ),
        one(
            TodoOp::Update,
            entry(Some("2"), Some("改名"), Some(TodoStatus::Pending))
        )
    );
    // A subject that is not a string is left out.
    assert_eq!(
        call_todos("TaskUpdate", json!({"taskId": "1", "subject": 3})),
        one(TodoOp::Update, entry(Some("1"), None, None))
    );
    for input in [
        json!({"status": "completed"}),
        json!({"taskId": 1, "status": "completed"}),
        json!({"taskId": "1", "status": "done"}),
        json!({"taskId": "1", "status": null}),
        json!({"taskId": "1", "status": 2}),
        json!(null),
    ] {
        assert_eq!(call_todos("TaskUpdate", input.clone()), None, "{input}");
    }
}

#[test]
fn todos_from_reads() {
    let read = Some(ToolTodos {
        op: TodoOp::Read,
        items: vec![],
    });
    for name in ["TaskGet", "TaskList"] {
        for input in [json!({}), json!({"taskId": "1"}), json!(null), json!("x")] {
            assert_eq!(call_todos(name, input), read, "{name}");
        }
    }
}

#[test]
fn todos_from_task_create() {
    // The call knows no id yet: nothing; any other tool: nothing.
    assert_eq!(
        call_todos("TaskCreate", json!({"subject": "回答", "description": "d"})),
        None
    );
    assert_eq!(call_todos("Bash", json!({"command": "ls"})), None);
    assert_eq!(call_todos("Task", json!({"description": "x"})), None);

    // The result's structured `task`.
    let task = json!({"task": {"id": "3", "subject": "回答", "description": "d"}});
    assert_eq!(
        result_todos(Some("TaskCreate"), Some(&task)),
        Some(ToolTodos {
            op: TodoOp::Add,
            items: vec![entry(Some("3"), Some("回答"), Some(TodoStatus::Pending))],
        })
    );
    for structured in [
        json!("User rejected tool use"),
        json!(null),
        json!([{"task": {"id": "3", "subject": "a"}}]),
        json!({}),
        json!({"task": "3"}),
        json!({"task": {"id": 3, "subject": "a"}}),
        json!({"task": {"id": "3"}}),
        json!({"task": {"subject": "a"}}),
        json!({"success": true, "taskId": "1", "updatedFields": ["status"]}),
    ] {
        assert_eq!(
            result_todos(Some("TaskCreate"), Some(&structured)),
            None,
            "{structured}"
        );
    }
    assert_eq!(result_todos(Some("TaskCreate"), None), None);
    // The same `task` from another tool, or from a call not seen: nothing.
    for name in [None, Some("TaskGet"), Some("TaskUpdate"), Some("Bash")] {
        assert_eq!(result_todos(name, Some(&task)), None, "{name:?}");
    }
}

#[test]
fn todos_ignore_input_truncation() {
    let todos: Vec<_> = (0..200)
        .map(|i| json!({"content": format!("to-do number {i}"), "status": "pending", "activeForm": "x"}))
        .collect();
    let input = json!({ "todos": todos });
    assert!(input_json(&input).unwrap().len() > MAX_INPUT_BYTES);
    let SessionEvent::ToolCall {
        input: input_text,
        todos,
        truncated,
        ..
    } = tool_call_event("t1", "TodoWrite", &input)
    else {
        panic!("not a tool call");
    };
    assert!(truncated);
    assert_eq!(input_text.unwrap().len(), MAX_INPUT_BYTES);
    let todos = todos.expect("todos of the whole list");
    assert_eq!(todos.op, TodoOp::Replace);
    assert_eq!(todos.items.len(), 200);
    assert_eq!(todos.items[199].text.as_deref(), Some("to-do number 199"));
}

#[test]
fn history_task_create_reads_tool_use_result() {
    // Handwritten: a `TaskCreate` and its result with `toolUseResult`; then two in one
    // response, whose results come in one entry (which `task` is whose cannot be told); a
    // rejected one; a `TaskGet`, whose result has a `task` too but adds nothing.
    let uuid = |n: u32| format!("00000000-0000-4000-8000-0000000000{n:02}");
    let row = |n: u32, value: serde_json::Value| {
        let mut value = value;
        value["uuid"] = json!(uuid(n));
        value["parentUuid"] = if n == 1 {
            json!(null)
        } else {
            json!(uuid(n - 1))
        };
        value["timestamp"] = json!(format!("2026-12-10T08:00:{n:02}.000Z"));
        line(value)
    };
    let create = |id: &str, subject: &str| {
        json!({"type": "tool_use", "id": id, "name": "TaskCreate",
               "input": {"subject": subject, "description": "d"}})
    };
    let result = |id: &str| json!({"type": "tool_result", "tool_use_id": id, "content": "Task created successfully"});
    let assistant = |id: &str, content: serde_json::Value| json!({"type": "assistant", "message": {"id": id, "role": "assistant", "content": content}});
    let content = [
        row(
            1,
            json!({"type": "user", "message": {"role": "user", "content": "Plan it"}}),
        ),
        row(2, assistant("msg_t1", json!([create("toolu_c1", "回答")]))),
        row(
            3,
            json!({"type": "user", "message": {"role": "user", "content": [result("toolu_c1")]},
                   "toolUseResult": {"task": {"id": "3", "subject": "回答"}}}),
        ),
        row(
            4,
            assistant(
                "msg_t2",
                json!([create("toolu_c2", "a"), create("toolu_c3", "b")]),
            ),
        ),
        row(
            5,
            json!({"type": "user", "message": {"role": "user", "content": [
                       result("toolu_c2"), result("toolu_c3")]},
                   "toolUseResult": {"task": {"id": "4", "subject": "a"}}}),
        ),
        row(6, assistant("msg_t3", json!([create("toolu_c4", "x")]))),
        row(
            7,
            json!({"type": "user", "message": {"role": "user", "content": [result("toolu_c4")]},
                   "toolUseResult": "User rejected tool use"}),
        ),
        row(
            8,
            assistant(
                "msg_t4",
                json!([{"type": "tool_use", "id": "toolu_g1", "name": "TaskGet",
                         "input": {"taskId": "3"}}]),
            ),
        ),
        row(
            9,
            json!({"type": "user", "message": {"role": "user", "content": [result("toolu_g1")]},
                   "toolUseResult": {"task": {"id": "3", "subject": "回答", "status": "completed"}}}),
        ),
    ]
    .concat();
    let todos: Vec<_> = transcript_items(&content)
        .into_iter()
        .filter_map(|item| match item {
            Item::Tool {
                tool_call_id: Some(id),
                todos,
                ..
            } => Some((id, todos)),
            _ => None,
        })
        .collect();
    assert_eq!(
        todos,
        [
            (
                "toolu_c1".to_string(),
                Some(ToolTodos {
                    op: TodoOp::Add,
                    items: vec![entry(Some("3"), Some("回答"), Some(TodoStatus::Pending))],
                })
            ),
            ("toolu_c2".to_string(), None),
            ("toolu_c3".to_string(), None),
            ("toolu_c4".to_string(), None),
            (
                "toolu_g1".to_string(),
                Some(ToolTodos {
                    op: TodoOp::Read,
                    items: vec![],
                })
            ),
        ]
    );
}

#[test]
fn history_shows_compactions() {
    // probe/claude-manual-history.jsonl (Claude Code 2.1.345), de-identified: the boundary,
    // the summary and the caveat come before the `/compact` record; the item follows it.
    assert_eq!(
        transcript_items(&fixture("compact_manual.jsonl")),
        [
            user("Say hi in one word"),
            assistant("你好", "msg_011ChwYPGJVHnNiS9f3fikwL"),
            user("/compact keep the greeting"),
            compaction(Trigger::Manual),
        ]
    );

    // probe/claude-empty-history.jsonl, de-identified: nothing to compact, no boundary.
    assert_eq!(
        transcript_items(&fixture("compact_empty.jsonl")),
        [user("/compact")]
    );

    // probe/claude-interrupt-history.jsonl, de-identified: cancelled twice, no boundary.
    let items = transcript_items(&fixture("compact_canceled.jsonl"));
    assert_eq!(
        labels(&items),
        [
            "user:Reply with OK only. Filler follows: <FILLER>\r\n",
            "assistant:OK",
            "user:/compact",
            "user:/compact",
            "user:Reply with OK only.",
            "assistant:OK",
        ]
    );

    // probe/claude-auto-history.jsonl, de-identified: after the user's message, before the
    // answer, as live.
    let items = labels(&transcript_items(&fixture("compact_auto.jsonl")));
    let short: Vec<&str> = items
        .iter()
        .map(|l| match l.find(['…', '\n']) {
            Some(cut) => &l[..cut],
            None => l.as_str(),
        })
        .collect();
    assert_eq!(items.len(), 7, "{items:?}");
    assert!(items[0].starts_with("user:Part 0"), "{items:?}");
    assert!(items[2].starts_with("user:Part 1") && items[2].contains('\n'));
    assert_eq!(
        [short[1], short[3], short[4], short[5], short[6]],
        [
            "assistant:OK",
            "assistant:OK",
            "user:Reply with OK only.",
            "compaction:Auto",
            "assistant:OK"
        ]
    );

    // probe/hub-claude-auto-tools-history.jsonl, de-identified: three between tool calls.
    assert_eq!(
        labels(&transcript_items(&fixture("compact_auto_tools.jsonl")))
            .iter()
            .map(|l| if l.starts_with("user:") { "user" } else { l })
            .collect::<Vec<_>>(),
        [
            "user",
            "tool",
            "tool",
            "compaction:Auto",
            "tool",
            "compaction:Auto",
            "tool",
            "tool",
            "compaction:Auto",
            "assistant:DONE",
        ]
    );
}

#[test]
fn history_pairs_manual_boundaries_with_compact() {
    let row = |n: u32, parent: Option<u32>, fields: serde_json::Value| {
        let uuid = |n: u32| format!("00000000-0000-4000-8000-{n:012}");
        let mut row = json!({"uuid": uuid(n), "parentUuid": parent.map(uuid)});
        for (key, value) in fields.as_object().unwrap() {
            row[key] = value.clone();
        }
        row.to_string()
    };
    let say = |text: &str| json!({"type": "user", "message": {"role": "user", "content": text}});
    let boundary = |metadata: serde_json::Value| {
        json!({"type": "system", "subtype": "compact_boundary",
               "logicalParentUuid": "00000000-0000-4000-8000-000000000001",
               "compactMetadata": metadata})
    };
    let command = json!({"type": "user", "message": {"role": "user", "content": [
        {"type": "text", "text": "<command-name>/compact</command-name>\n<command-message>compact</command-message>\n<command-args>  keep\nthis  </command-args>"}]}});
    // The chain's leaf is a message: a file ending on a boundary ends on its summary.
    let summary = json!({"type": "user", "isCompactSummary": true,
                         "message": {"role": "user", "content": "Fixture compact summary"}});
    let items = |rows: Vec<String>| labels(&transcript_items(&rows.join("\n")));
    // A first message, then `second` (a boundary) and `third` after it.
    let chain = |second: serde_json::Value, third: serde_json::Value| {
        items(vec![
            row(1, None, say("one")),
            row(2, None, second),
            row(3, Some(2), third),
        ])
    };

    // A manual boundary paired with its `/compact` (args across lines, stripped).
    assert_eq!(
        chain(boundary(json!({"trigger": "manual"})), command.clone()),
        ["user:one", "user:/compact keep\nthis", "compaction:Manual"]
    );
    // Not followed by `/compact`: where the boundary is, manual.
    assert_eq!(
        chain(boundary(json!({"trigger": "manual"})), say("two")),
        ["user:one", "compaction:Manual", "user:two"]
    );
    // No trigger: paired, manual; else automatic. At the end of the file too.
    assert_eq!(
        chain(boundary(json!({})), command.clone()),
        ["user:one", "user:/compact keep\nthis", "compaction:Manual"]
    );
    assert_eq!(
        chain(boundary(json!({"preTokens": 5})), say("two")),
        ["user:one", "compaction:Auto", "user:two"]
    );
    assert_eq!(
        chain(boundary(json!({"trigger": "manual"})), summary.clone()),
        ["user:one", "compaction:Manual"]
    );
    let no_metadata = json!({"type": "system", "subtype": "compact_boundary",
                             "logicalParentUuid": "00000000-0000-4000-8000-000000000001"});
    assert_eq!(chain(no_metadata, summary), ["user:one", "compaction:Auto"]);
    // A trigger not known is automatic, where the boundary is, even before `/compact`.
    assert_eq!(
        chain(boundary(json!({"trigger": "later"})), command.clone()),
        ["user:one", "compaction:Auto", "user:/compact keep\nthis"]
    );
    // `/compact` with no boundary: the bubble only.
    assert_eq!(
        items(vec![row(1, None, say("one")), row(2, Some(1), command)]),
        ["user:one", "user:/compact keep\nthis"]
    );
}

const PICTURE_TOOL: &str = "mcp__alweice-hub__render_html";
const PICTURE_ID: &str = "3b9e6c1d2a4f40b8a1c3e5f7091b2d4e";

/// The title, kind, target, picture, diff and to-do change of the `tool_call` of a call to
/// `name` with `input`.
type PictureCallDetails = (
    String,
    Option<ToolKind>,
    Option<String>,
    Option<PictureCall>,
    Option<ToolDiff>,
    Option<ToolTodos>,
);

fn picture_call_of(name: &str, input: serde_json::Value) -> PictureCallDetails {
    match tool_call_event("toolu_01", name, &input) {
        SessionEvent::ToolCall {
            title,
            kind,
            target,
            picture,
            diff,
            todos,
            input: input_text,
            ..
        } => {
            assert_eq!(input_text, input_json(&input));
            (title, kind, target, picture.map(|p| *p), diff, todos)
        }
        other => panic!("not a tool call: {other:?}"),
    }
}

fn picture(path: &str, title: Option<&str>) -> Option<PictureCall> {
    Some(PictureCall {
        path: path.into(),
        title: title.map(Into::into),
    })
}

#[test]
fn picture_call_details() {
    let titled = "Pinia vs composable";
    assert_eq!(
        picture_call_of(
            PICTURE_TOOL,
            json!({"path": "C:\\d\\flow.html", "title": titled})
        ),
        (
            titled.into(),
            Some(ToolKind::Picture),
            Some(titled.into()),
            picture("C:\\d\\flow.html", Some(titled)),
            None,
            None
        )
    );
    // Without a title, or an empty one: the file's name, whichever separator the path uses.
    for (input, path) in [
        (json!({"path": "C:\\d\\flow.html"}), "C:\\d\\flow.html"),
        (
            json!({"path": "C:\\d\\flow.html", "title": ""}),
            "C:\\d\\flow.html",
        ),
        (
            json!({"path": "/home/u/d/flow.html"}),
            "/home/u/d/flow.html",
        ),
        (
            json!({"path": "/home/u/d/flow.html", "title": null}),
            "/home/u/d/flow.html",
        ),
    ] {
        assert_eq!(
            picture_call_of(PICTURE_TOOL, input.clone()),
            (
                "flow.html".into(),
                Some(ToolKind::Picture),
                Some("flow.html".into()),
                picture(path, None),
                None,
                None
            ),
            "{input}"
        );
    }
    // A title of several lines: the card shows its first line, the picture keeps it whole.
    let (title, _, target, shown, _, _) = picture_call_of(
        PICTURE_TOOL,
        json!({"path": "C:\\d\\flow.html", "title": "Flow\nsecond line"}),
    );
    assert_eq!((title.as_str(), target.as_deref()), ("Flow", Some("Flow")));
    assert_eq!(
        shown,
        picture("C:\\d\\flow.html", Some("Flow\nsecond line"))
    );
    // No path (or not a string): still a picture card, which the tool will fail.
    for input in [
        json!({}),
        json!({"path": 3}),
        json!({"path": ""}),
        json!(null),
    ] {
        assert_eq!(
            picture_call_of(PICTURE_TOOL, input.clone()),
            (
                "render_html".into(),
                Some(ToolKind::Picture),
                Some("render_html".into()),
                picture("", None),
                None,
                None
            ),
            "{input}"
        );
    }
    // Other MCP tools stay as they were.
    for name in [
        "mcp__other__render_html",
        "mcp__alweice-hub__other",
        "render_html",
    ] {
        let input = json!({"path": "C:\\d\\flow.html", "title": titled});
        assert_eq!(
            picture_call_of(name, input.clone()),
            (
                tool_title(name, &input),
                Some(ToolKind::Other),
                Some("C:\\d\\flow.html".into()),
                None,
                None,
                None
            ),
            "{name}"
        );
        assert_eq!(tool_title(name, &input), format!("{name} C:\\d\\flow.html"));
    }
}

/// The `ok`, output, kind, title, target and picture of the `tool_result` of `block`, for a
/// call to `name`.
type PictureResultDetails = (
    bool,
    Option<String>,
    Option<ToolKind>,
    Option<String>,
    Option<String>,
    Option<PictureShown>,
);

fn picture_result_of(block: serde_json::Value, name: Option<&str>) -> PictureResultDetails {
    match tool_result_event(&block, name, None) {
        Some(SessionEvent::ToolResult {
            ok,
            output,
            kind,
            title,
            target,
            picture,
            diff: None,
            todos: None,
            ..
        }) => (ok, output, kind, title, target, picture.map(|p| *p)),
        other => panic!("not a plain tool result: {other:?}"),
    }
}

#[test]
fn picture_result_details() {
    let shown = format!("Shown in the conversation as picture {PICTURE_ID}.");
    let success = json!({"tool_use_id": "toolu_01", "type": "tool_result", "content": [{"type": "text", "text": shown}]});
    assert_eq!(
        picture_result_of(success.clone(), Some(PICTURE_TOOL)),
        (
            true,
            Some(shown.clone()),
            Some(ToolKind::Picture),
            None,
            None,
            Some(PictureShown {
                id: PICTURE_ID.into()
            })
        )
    );
    // Failed: the reason is the output, and there is no picture.
    let reason = "Pictures cannot load anything from outside: https://cdn.example/x.js. Use /picture-lib/... or put it inline.";
    let failure = json!({"type": "tool_result", "content": reason, "is_error": true, "tool_use_id": "toolu_01"});
    assert_eq!(
        picture_result_of(failure, Some(PICTURE_TOOL)),
        (
            false,
            Some(reason.into()),
            Some(ToolKind::Picture),
            None,
            None,
            None
        )
    );
    // Succeeded without the sentence: no picture.
    let other = json!({"tool_use_id": "toolu_01", "type": "tool_result", "content": [{"type": "text", "text": "Shown in the conversation."}]});
    assert_eq!(
        picture_result_of(other, Some(PICTURE_TOOL)),
        (
            true,
            Some("Shown in the conversation.".into()),
            Some(ToolKind::Picture),
            None,
            None,
            None
        )
    );
    // The sentence in a failed result is not a picture.
    let failed_sentence = json!({"tool_use_id": "toolu_01", "type": "tool_result", "content": shown, "is_error": true});
    assert_eq!(
        picture_result_of(failed_sentence, Some(PICTURE_TOOL)).5,
        None
    );
    // The call was not seen, or is another tool: as before.
    for name in [None, Some("mcp__other__render_html")] {
        assert_eq!(
            picture_result_of(success.clone(), name),
            (true, Some(shown.clone()), None, None, None, None),
            "{name:?}"
        );
    }
}

/// The two picture tool items of `picture.jsonl` and `live/turn_picture.jsonl` (Claude Code
/// 2.1.345): the first failed, the second showed the picture.
pub(super) fn picture_items() -> [Item; 2] {
    let path = "C:\\Users\\alway\\AppData\\Local\\Temp\\tmp.DFem3cR8he\\login-flow.html";
    let input = json!({"path": path, "title": "使用者登入流程"});
    let item = |id: &str, ok: bool, output: String, shown: Option<&str>| Item::Tool {
        title: "使用者登入流程".into(),
        ok: Some(ok),
        tool_call_id: Some(id.into()),
        kind: Some(ToolKind::Picture),
        target: Some("使用者登入流程".into()),
        input: input_json(&input),
        output: Some(output),
        diff: None,
        todos: None,
        picture: Some(Box::new(ToolPicture {
            id: shown.map(Into::into),
            path: path.into(),
            title: Some("使用者登入流程".into()),
        })),
        truncated: false,
    };
    [
        item(
            "toolu_01VX2SqKTZ9Kj1DzNJVhrwX2",
            false,
            "Pictures cannot load anything from outside: https://cdn.example/x.js. Use /picture-lib/... or put it inline.".into(),
            None,
        ),
        item(
            "toolu_01McDLBUswHwnELerGZbCpGU",
            true,
            format!("Shown in the conversation as picture {PICTURE_ID}."),
            Some(PICTURE_ID),
        ),
    ]
}

#[test]
fn picture_history_has_details() {
    // probe/claude-probe11-transcript.jsonl lines 51, 52, 65, 66 (Claude Code 2.1.345), chain
    // rewritten
    let items = transcript_items(&fixture("picture.jsonl"));
    assert_eq!(items[0], user("請畫一張使用者登入流程圖"));
    let tools: Vec<Item> = items
        .into_iter()
        .filter(|item| matches!(item, Item::Tool { .. }))
        .collect();
    assert_eq!(tools, picture_items());
}

/// The message the user sent mid-turn in `queued_command.jsonl`.
const MID_TURN: &str = "mid_turn:New message A: include the word APPLE in your next reply, and \
                        start no more commands.";

/// `labels` with only the first word of what the assistant says.
fn short_labels(items: &[Item]) -> Vec<String> {
    labels(items)
        .into_iter()
        .map(|label| match label.strip_prefix("assistant:") {
            Some(text) => format!("assistant:{}", text.split_whitespace().next().unwrap()),
            None => label,
        })
        .collect()
}

#[test]
fn history_shows_mid_turn_messages() {
    // PRD-49 R3 (Claude Code 2.1.356), de-identified and shortened: read when a command was
    // moved to the background.
    let items = transcript_items(&fixture("queued_command.jsonl"));
    let first = &short_labels(&items)[..5];
    assert!(first[0].starts_with("user:Run this one shell command"));
    assert_eq!(first[1..], ["tool", "tool", MID_TURN, "assistant:APPLE"]);
}

/// An entry of a session file: number `n`, below `parent`.
fn entry_below(n: u32, parent: Option<u32>, fields: &serde_json::Value) -> String {
    let uuid = |n: u32| format!("00000000-0000-4000-8000-{n:012}");
    let mut entry = json!({"uuid": uuid(n), "parentUuid": parent.map(uuid)});
    for (key, value) in fields.as_object().unwrap() {
        entry[key] = value.clone();
    }
    entry.to_string()
}

/// The labels of a first message, then `entries` one below the other, then an answer.
fn labels_with(entries: &[serde_json::Value]) -> Vec<String> {
    let say =
        |role: &str, text: &str| json!({"type": role, "message": {"role": role, "content": text}});
    let mut all = vec![say("user", "one")];
    all.extend_from_slice(entries);
    all.push(say("assistant", "ok"));
    let rows: Vec<String> = (1..)
        .zip(&all)
        .map(|(n, fields)| entry_below(n, (n > 1).then(|| n - 1), fields))
        .collect();
    labels(&transcript_items(&rows.join("\n")))
}

#[test]
fn history_skips_other_queued_commands() {
    // After the second message: a sub-agent's message and its report, then two notices of
    // background work.
    let content = fixture("queued_command.jsonl");
    assert_eq!(content.matches("\"type\":\"queued_command\"").count(), 5);
    let items = short_labels(&transcript_items(&content));
    assert!(items[5].starts_with("user:Do two things."), "{items:?}");
    assert_eq!(items[6..], ["tool", "tool", "assistant:The"]);

    // Handwritten, each a change to one that is shown.
    let queued = json!({"type": "attachment", "attachment": {
        "type": "queued_command", "commandMode": "prompt", "prompt": "two"}});
    assert_eq!(
        labels_with(std::slice::from_ref(&queued)),
        ["user:one", "mid_turn:two", "assistant:ok"]
    );
    type Change<'a> = &'a dyn Fn(&mut serde_json::Value);
    let changed = |change: Change| {
        let mut entry = queued.clone();
        change(&mut entry);
        labels_with(&[entry])
    };
    let skipped: [(&str, Change); 8] = [
        ("mode", &|e| {
            e["attachment"]["commandMode"] = json!("task-notification")
        }),
        ("meta", &|e| e["attachment"]["isMeta"] = json!(true)),
        ("peer", &|e| {
            e["attachment"]["origin"] = json!({"kind": "peer"})
        }),
        ("sidechain", &|e| e["isSidechain"] = json!(true)),
        ("other attachment", &|e| {
            e["attachment"]["type"] = json!("date")
        }),
        ("blank", &|e| e["attachment"]["prompt"] = json!(" \n\t")),
        ("command", &|e| {
            e["attachment"]["prompt"] = json!("<command-name>/clear</command-name>");
        }),
        ("no text", &|e| {
            e["attachment"]["prompt"] = json!([{"type": "image"}, {"type": "text", "text": " "}]);
        }),
    ];
    for (what, change) in skipped {
        assert_eq!(changed(change), ["user:one", "assistant:ok"], "{what}");
    }

    // Typed in a terminal; and in blocks.
    assert_eq!(
        changed(&|e| {
            e["attachment"]["origin"] = json!({"kind": "human"});
            e["attachment"]["prompt"] = json!([
                {"type": "text", "text": "two"},
                {"type": "image"},
                {"type": "text", "text": "three"},
            ]);
        }),
        ["user:one", "mid_turn:two\nthree", "assistant:ok"]
    );
}

#[test]
fn history_ends_with_a_mid_turn_message() {
    // The recording cut where the agent had read the message and not answered yet: right after
    // it, and after another attachment.
    let content = fixture("queued_command.jsonl");
    let lines: Vec<&str> = content.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.contains("\"type\":\"queued_command\""))
        .unwrap();
    for end in [at, at + 1] {
        let items = transcript_items(&lines[..=end].join("\n"));
        assert_eq!(labels(&items)[1..], ["tool", "tool", MID_TURN]);
    }
    // Several, in order; what is not the user's stays out.
    let more = |n: u32, prompt: &str, mode: &str| {
        entry_below(
            n,
            Some(n - 1),
            &json!({"type": "attachment", "attachment": {
            "type": "queued_command", "commandMode": mode, "prompt": prompt}}),
        )
    };
    let first = json!({"type": "user", "message": {"role": "user", "content": "one"}});
    let rows = [
        entry_below(1, None, &first),
        more(2, "two", "prompt"),
        more(3, "notice", "task-notification"),
        more(4, "three", "prompt"),
    ];
    assert_eq!(
        labels(&transcript_items(&rows.join("\n"))),
        ["user:one", "mid_turn:two", "mid_turn:three"]
    );
}

#[test]
fn history_shows_the_pictures_the_text_names() {
    let image = json!({"type": "image",
        "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}});
    let text = |text: &str| json!({"type": "text", "text": text});
    let say = |content: serde_json::Value| json!({"type": "user", "message": {"role": "user", "content": content}});
    let (one, two) = (picture_line("01"), picture_line("02"));
    let rows = [
        say(json!([
            image,
            image,
            text(&format!("look\n\n{one}\n{two}"))
        ])),
        say(json!([image, text(&one)])),
        // Pasted in a terminal: nothing names it.
        say(json!([image, text("from a terminal")])),
        say(json!([image])),
        json!({"type": "attachment", "attachment": {
            "type": "queued_command", "commandMode": "prompt",
            "prompt": [image, text(&format!("while it works\n\n{two}"))]}}),
    ];
    let content: Vec<String> = (1..)
        .zip(&rows)
        .map(|(n, fields)| entry_below(n, (n > 1).then(|| n - 1), fields))
        .collect();
    let user = |text: &str, mid_turn, ids: &[&str]| Item::User {
        text: text.to_string(),
        sent: true,
        mid_turn,
        pictures: ids.iter().map(|n| picture_id(n)).collect(),
        mail: None,
        notes: Vec::new(),
    };
    assert_eq!(
        transcript_items(&content.join("\n")),
        [
            user("look", false, &["01", "02"]),
            user("", false, &["01"]),
            user("from a terminal", false, &[]),
            user("while it works", true, &["02"]),
        ]
    );
}

#[test]
fn a_title_never_shows_the_line_of_a_picture() {
    let row = |text: &str| {
        let entry =
            json!({"type": "user", "message": {"content": [{"type": "text", "text": text}]}});
        format!("{entry}\n")
    };
    let last = |text: &str| format!("{}\n", json!({"type": "last-prompt", "lastPrompt": text}));
    let line = picture_line("01");
    let sent = format!("What is\nthis?\n\n{line}");
    assert_eq!(title_of(&row(&sent), "").as_deref(), Some("What is this?"));
    assert_eq!(title_of(&row(&line), "").as_deref(), Some("Picture"));
    assert_eq!(
        title_of("", &last(&sent)).as_deref(),
        Some("What is\nthis?")
    );
    // Cut to 200 characters in the middle of the line.
    let long = "word ".repeat(36);
    let cut = title_of(&row(&format!("{long}\n\n{line}")), "");
    assert_eq!(cut.as_deref(), Some(long.trim_end()));
}

#[tokio::test]
async fn a_session_that_starts_with_a_large_picture_is_listed() {
    let (_h, home) = real_tempdir();
    let (_w, work) = real_tempdir();
    // As Claude Code 2.1.356 writes the row: the picture first, `cwd` last.
    let row = |text: &str| {
        let data = "A".repeat(3 * LITE_READ_BUF_SIZE);
        let content = json!([
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}},
            {"type": "text", "text": text},
        ]);
        format!(
            r#"{{"parentUuid":null,"type":"user","message":{{"role":"user","content":{content}}},"uuid":"00000000-0000-4000-8000-000000000001","cwd":{}}}"#,
            json!(work)
        ) + "\n"
    };
    let line = picture_line("01");
    session_file(
        &home.join(".claude"),
        &work,
        ID,
        &row(&format!("What is this?\n\n{line}")),
    );
    let env = env(&home);
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    let listed = driver().list_existing(ctx, &work).await.unwrap();
    let titles: Vec<&str> = listed.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["What is this?"]);
    let read = driver().history(ctx, ID, &work).await.unwrap();
    assert_eq!(read.title.as_deref(), Some("What is this?"));
    assert_eq!(read.items.len(), 1);
}

#[test]
fn history_tells_merged_messages_with_pictures_apart() {
    // What Claude Code 2.1.356 writes of messages still unread at the end of a turn.
    let image = json!({"type": "image",
        "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}});
    let text = |text: String| json!({"type": "text", "text": text});
    let items_of = |content: serde_json::Value| {
        let row = json!({"type": "user", "message": {"role": "user", "content": content}});
        transcript_items(&entry_below(1, None, &row))
    };
    let shown = |typed: &str, mid_turn, ids: &[&str]| Item::User {
        text: typed.to_string(),
        sent: true,
        mid_turn,
        pictures: ids.iter().map(|n| picture_id(n)).collect(),
        mail: None,
        notes: Vec::new(),
    };
    let (one, two) = (picture_line("01"), picture_line("02"));
    assert_eq!(
        items_of(json!([
            image,
            text(format!("look\n\n{one}\n")),
            text("and also this\n".to_string()),
            image,
            text(two),
        ])),
        [
            shown("look", false, &["01"]),
            shown("and also this", true, &[]),
            shown("", true, &["02"]),
        ]
    );
    // Without pictures, as before.
    assert_eq!(
        items_of(json!([text("a\n".to_string()), text("b".to_string())])),
        [shown("a\n\nb", false, &[])]
    );
}

#[test]
fn history_tells_merged_messages_with_files_apart() {
    let picture = picture_line("01");
    let one = "look\n\n[File: C:\\w\\log [v2].txt]".to_string();
    let two = "[File: /w/a.log]\n[File: /w/b.log]".to_string();
    let plain = "and also\nthis".to_string();
    let both = format!("{one}\n\n{picture}");
    let shown = |content: serde_json::Value, queued: &[&String]| -> Vec<(String, bool, usize)> {
        let row = json!({"type": "user", "message": {"role": "user", "content": content},
            "mergedSendUuids": vec!["x"; queued.len() - 1]});
        let mut lines: Vec<String> = queued
            .iter()
            .map(|text| {
                json!({"type": "queue-operation", "operation": "enqueue", "content": text})
                    .to_string()
            })
            .collect();
        lines.push(entry_below(1, None, &row));
        transcript_items(&lines.join("\n"))
            .into_iter()
            .map(|item| match item {
                Item::User {
                    text,
                    mid_turn,
                    pictures,
                    ..
                } => (text, mid_turn, pictures.len()),
                other => panic!("{other:?}"),
            })
            .collect()
    };
    // Strings become one string; with a picture among them they stay blocks.
    for (first, second) in [(&one, &plain), (&plain, &two), (&one, &two), (&two, &one)] {
        let want = [(first.clone(), false, 0), (second.clone(), true, 0)];
        let merged = json!(format!("{first}\n{second}"));
        assert_eq!(shown(merged, &[first, second]), want);
        let blocks = json!([
            {"type": "text", "text": format!("{first}\n")},
            {"type": "text", "text": second},
        ]);
        assert_eq!(shown(blocks, &[first, second]), want);
    }
    let blocks = json!([
        {"type": "text", "text": format!("{both}\n")},
        {"type": "text", "text": two},
    ]);
    assert_eq!(
        shown(blocks, &[&both, &two]),
        [(one.clone(), false, 1), (two.clone(), true, 0)]
    );
    // A line like one further up is the user's own: they stay one item, as without files.
    let typed = "[File: /w/a.log]\nis it".to_string();
    let merged = format!("{typed}\n{plain}");
    assert_eq!(
        shown(json!(merged), &[&typed, &plain]),
        [(merged.clone(), false, 0)]
    );
}

#[test]
fn history_shows_mail() {
    // PRD-57 R1 and R2 (Claude Code 2.1.358, 2026-12-26), de-identified: unread when a turn of
    // only text ended, then read while a command ran.
    let items = transcript_items(&fixture("mail.jsonl"));
    let users = user_items(&items);
    assert_eq!(users[0], (IDLE_MAIL.1, false, Some(IDLE_MAIL.0)));
    assert!(users[1].0.starts_with("Without any tool"));
    assert_eq!(
        users[2..4],
        [
            (BUSY_MAIL.1, false, Some(BUSY_MAIL.0)),
            (AFTER_BUSY_MAIL, true, None)
        ]
    );
    assert!(users[4].0.starts_with("Run this one shell command"));
    assert_eq!(
        users[5..],
        [
            ("第三封信\n\n請在回答裡寫 CHERRY。", true, Some("修登入")),
            ("Also include the word MELON.", true, None)
        ]
    );
}

#[test]
fn history_splits_merged_messages_only_when_sure() {
    let enqueue = |text: &str| {
        json!({"type": "queue-operation", "operation": "enqueue", "content": text}).to_string()
    };
    let (mail, other) = (mail_prompt("one\ntwo"), mail_prompt("three"));
    let shown = |queued: &[&str], text: &str, merged: usize| -> Vec<(String, bool, bool)> {
        let row = json!({"type": "user", "message": {"role": "user", "content": text},
            "mergedSendUuids": vec!["x"; merged]});
        let mut lines: Vec<String> = queued.iter().map(|text| enqueue(text)).collect();
        lines.push(entry_below(1, None, &row));
        user_items(&transcript_items(&lines.join("\n")))
            .into_iter()
            .map(|(text, mid_turn, from)| (text.to_string(), mid_turn, from.is_some()))
            .collect()
    };
    let item = |text: &str, mid_turn, is_mail| (text.to_string(), mid_turn, is_mail);

    // What is typed first, a mail in the middle, and one read earlier between them.
    let text = format!("a\nb\n{mail}\nc\n{other}");
    assert_eq!(
        shown(
            &["old", "a\nb", &mail, "read before", "c", &other],
            &text,
            3
        ),
        [
            item("a\nb", false, false),
            item("one\ntwo", true, true),
            item("c", true, false),
            item("three", true, true),
        ]
    );
    // No record of what was sent, or not as many as it says: nothing is guessed.
    let text = format!("{mail}\nc");
    let joined = [item("one\ntwo\nc", false, true)];
    assert_eq!(shown(&[], &text, 1), joined);
    assert_eq!(shown(&[&mail, "c"], &text, 2), joined);
    assert_eq!(shown(&[&mail, "c"], &text, 0), joined);
    // Without a mail they stay one item.
    assert_eq!(shown(&["a", "b"], "a\nb", 1), [item("a\nb", false, false)]);
}

#[test]
fn history_tells_mail_in_blocks_apart() {
    let mail = mail_prompt("Done?");
    let text = |text: String| json!({"type": "text", "text": text});
    let row = json!({"type": "user", "message": {"role": "user",
        "content": [text("a\n".to_string()), text(format!("{mail}\n")), text("b".to_string())]}});
    assert_eq!(
        user_items(&transcript_items(&entry_below(1, None, &row))),
        [
            ("a", false, None),
            ("Done?", true, Some("修登入")),
            ("b", true, None)
        ]
    );
}

#[test]
fn a_title_is_of_the_mails_own_text() {
    let last = |text: &str| format!("{}\n", json!({"type": "last-prompt", "lastPrompt": text}));
    let whole = mail_prompt("Done?\nsecond");
    let title = |text: &str| title_of("", &last(text));
    assert_eq!(title(&whole).as_deref(), Some("Done?"));
    assert_eq!(
        title(&whole.replace('\n', " ")).as_deref(),
        Some("Done? second")
    );
    // Claude Code itself cuts it, and so does reading the first prompt. Empty, not `None`: a
    // conversation without a title is not listed.
    let recorded = fixture("mail.jsonl");
    assert_eq!(title_of(&recorded, "").as_deref(), Some(""));
    let cut = recorded.lines().find(|line| line.contains("last-prompt"));
    assert_eq!(title_of("", cut.unwrap()).as_deref(), Some(""));
}

#[test]
fn variables_in_the_settings() {
    let edit = Claude.variables_file().unwrap().edit;
    // None is special, not even one that says where the account is.
    let names = [
        "ANTHROPIC_API_KEY",
        "CLAUDE_CONFIG_DIR",
        "CODEX_HOME",
        "HOME",
        "PATH",
        "USERPROFILE",
    ];
    let set = names.map(|name| (name.to_string(), "x".to_string())).into();
    let unset = ["OLD".to_string()].into();
    let before = r#"{"env": { "OLD": "1" }, "model": "x"}"#;
    let with = r#"{"env": { "ANTHROPIC_API_KEY": "x", "CLAUDE_CONFIG_DIR": "x", "CODEX_HOME": "x", "HOME": "x", "PATH": "x", "USERPROFILE": "x" }, "model": "x"}"#;
    let edited = edit(Some(before), &set, &unset);
    assert_eq!(edited, Ok(Edited::To(with.to_string())));
    let edited = edit(Some(r#"{"env": []}"#), &set, &unset);
    let why = "env in settings.json is not an object";
    assert_eq!(edited, Err(ProjectProblem::Failed(why.to_string())));
}

#[test]
fn history_shows_what_a_team_sends_as_live() {
    // In the shapes of `mail.jsonl`: alone, joined into one string, and in blocks.
    let row = |content: serde_json::Value, merged: usize| {
        let row = json!({"type": "user", "message": {"role": "user", "content": content},
            "mergedSendUuids": vec!["x"; merged]});
        entry_below(1, None, &row)
    };
    let enqueue = |text: &str| {
        json!({"type": "queue-operation", "operation": "enqueue", "content": text}).to_string()
    };
    let block = |text: String| json!({"type": "text", "text": text});
    for (prompt, item) in team_prompts() {
        let alone = transcript_items(&row(json!(prompt), 0));
        assert_eq!(alone, std::slice::from_ref(&item));

        let typed = "typed\nby hand";
        for (first, second, want) in [
            (
                prompt.as_str(),
                typed,
                [item.clone(), read_mid_turn(user(typed))],
            ),
            (
                typed,
                prompt.as_str(),
                [user(typed), read_mid_turn(item.clone())],
            ),
        ] {
            let lines = [
                enqueue(first),
                enqueue(second),
                row(json!(format!("{first}\n{second}")), 1),
            ];
            assert_eq!(transcript_items(&lines.join("\n")), want);
            let blocks = json!([block(format!("{first}\n")), block(second.to_string())]);
            assert_eq!(transcript_items(&row(blocks, 1)), want);
        }
    }
}

#[test]
fn team_cards() {
    // The recorded turn with the Hub's picture tool, for other tools.
    let recorded = fixture("picture.jsonl");
    let shown = format!("Shown in the conversation as picture {PICTURE_ID}.");
    let tool_items = |server: &str, tool: &str, arguments: &serde_json::Value| {
        let name = format!("mcp__{server}__{tool}");
        let lines: Vec<String> = recorded
            .lines()
            .map(|line| {
                let mut row: serde_json::Value = serde_json::from_str(line).unwrap();
                let blocks = row["message"]["content"].as_array_mut();
                for block in blocks.into_iter().flatten() {
                    if block["name"] == PICTURE_TOOL {
                        block["name"] = json!(name);
                        block["input"] = arguments.clone();
                    }
                }
                row.to_string()
            })
            .collect();
        transcript_items(&lines.join("\n"))
            .into_iter()
            .filter(
                |item| matches!(item, Item::Tool { output, .. } if output.as_ref() == Some(&shown)),
            )
            .collect::<Vec<_>>()
    };
    let block = json!({"type": "tool_result", "tool_use_id": "toolu_01", "content": "ok"});
    for (tool, arguments) in team_calls() {
        let name = format!("mcp__alweice-hub__{tool}");
        let events = [
            tool_call_event("toolu_01", &name, &arguments),
            tool_result_event(&block, Some(&name), None).unwrap(),
        ];
        assert_team_card(&events, tool, &arguments);

        let items = tool_items("alweice-hub", tool, &arguments);
        let [
            Item::Tool {
                title,
                kind,
                target,
                input,
                picture,
                ..
            },
        ] = &items[..]
        else {
            panic!("{items:?}");
        };
        assert_eq!((title.as_str(), target.as_deref()), (tool, Some(tool)));
        assert_eq!((*kind, picture), (Some(ToolKind::Team), &None));
        assert_eq!(*input, input_json(&arguments));
    }
    let arguments = json!({"worker": "01MB"});
    for (server, tool) in NOT_TEAM_CALLS {
        let name = format!("mcp__{server}__{tool}");
        assert_eq!(
            picture_call_of(&name, arguments.clone()),
            (
                format!("{name} 01MB"),
                Some(ToolKind::Other),
                Some("01MB".into()),
                None,
                None,
                None
            )
        );
        let result = tool_result_event(&block, Some(&name), None);
        assert!(matches!(
            result,
            Some(SessionEvent::ToolResult { kind: None, .. })
        ));
    }
}

#[test]
fn a_long_team_input_is_cut_as_json() {
    let input = json!({"worker": "01MB", "note": "a".repeat(60 * 1024)});
    let SessionEvent::ToolCall {
        input: Some(input),
        truncated: true,
        ..
    } = tool_call_event("toolu_01", "mcp__alweice-hub__ask_user", &input)
    else {
        panic!("not cut");
    };
    let input: serde_json::Value = serde_json::from_str(&input).unwrap();
    assert_eq!(input["worker"], "01MB");
}
