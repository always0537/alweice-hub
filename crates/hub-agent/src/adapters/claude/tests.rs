//! The Claude adapter's session reading, on temporary account and working folders.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;

use super::paths::{
    canonicalize_path, find_project_dir, read_session_file, sanitize_path, simple_hash,
};
use super::tool_title::tool_title;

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
