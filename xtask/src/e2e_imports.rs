//! `cargo xtask check-e2e-imports`: every Playwright spec takes `test` from `./helpers`.
//!
//! `cargo xtask e2e` gives each Playwright worker a core of its own, and only the helpers' `test`
//! points `baseURL` at it. A spec in `web/e2e/` (`*.spec.ts`, not recursive) fails when an
//! `import` statement from `@playwright/test` (not `import type`) gets the value `test`: a named
//! `test` without a `type` prefix (also `test as x`, and `default as x`), a default import (the
//! module's default export is `test`), or a namespace import (`x.test` gets around the rule).
//! `expect` and types may still come from `@playwright/test`.
//!
//! Only statements whose `import` keyword starts a line are read, so comments and type
//! expressions like `import('@playwright/test').Browser` are not; a statement may span lines.

use std::path::Path;

use crate::repo_root;

const MODULE: &str = "@playwright/test";

/// The problems of one spec; `file` is its file name in `web/e2e/`.
pub fn check(file: &str, text: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let mut offset = 0;
    for (index, line) in text.split_inclusive('\n').enumerate() {
        let start = offset;
        offset += line.len();
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix("import") else {
            continue;
        };
        if !rest.starts_with(|c: char| c.is_whitespace() || c == '{' || c == '*') {
            continue;
        }
        let after = start + (line.len() - trimmed.len()) + "import".len();
        if let Some((clause, module)) = statement(&text[after..])
            && module == MODULE
            && gets_test(&clause)
        {
            problems.push(format!(
                "web/e2e/{file}:{}: import test from './helpers', not '{MODULE}' \
                 (each worker has its own core)",
                index + 1
            ));
        }
    }
    problems
}

/// The clause (between `import` and `from`, comments removed) and the module of the statement
/// that `text` (what follows the `import` keyword) holds; `None` for a side-effect import or one
/// that does not end in a module.
fn statement(text: &str) -> Option<(String, String)> {
    let quote_at = text.find(['\'', '"'])?;
    let quote = text[quote_at..].chars().next()?;
    let module_len = text[quote_at + 1..].find(quote)?;
    let module = text[quote_at + 1..quote_at + 1 + module_len].to_string();
    let clause = strip_comments(&text[..quote_at]);
    let clause = clause.trim_end().strip_suffix("from")?;
    Some((clause.trim().to_string(), module))
}

fn strip_comments(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("//") {
            rest = after.find('\n').map_or("", |i| &after[i..]);
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after.find("*/").map_or("", |i| &after[i + 2..]);
            out.push(' ');
        } else {
            let c = rest.chars().next().unwrap_or(' ');
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// Whether an import clause gets the value `test` from `@playwright/test`.
fn gets_test(clause: &str) -> bool {
    if let Some(after) = clause.strip_prefix("type")
        && after.starts_with(|c: char| c.is_whitespace() || c == '{' || c == '*')
    {
        return false;
    }
    let (outside, named) = match (clause.find('{'), clause.rfind('}')) {
        (Some(open), Some(close)) if open < close => (
            format!("{} {}", &clause[..open], &clause[close + 1..]),
            &clause[open + 1..close],
        ),
        _ => (clause.to_string(), ""),
    };
    if outside.contains('*') {
        return true;
    }
    let default = outside.trim().trim_end_matches(',').trim();
    if !default.is_empty() {
        return true;
    }
    named.split(',').any(|item| {
        let item = item.trim();
        if item.starts_with("type ") || item.starts_with("type\t") || item.starts_with("type\n") {
            return false;
        }
        let name = item.split_whitespace().next().unwrap_or("");
        let name = name.trim_matches(|c| c == '\'' || c == '"');
        name == "test" || name == "default"
    })
}

/// Checks every `*.spec.ts` in `dir` (not its subfolders).
pub fn check_dir(dir: &Path) -> Result<Vec<String>, String> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("Cannot read {}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".spec.ts"))
        })
        .collect();
    files.sort();
    let mut problems = Vec::new();
    for path in files {
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        problems.extend(check(&name, &text));
    }
    Ok(problems)
}

pub fn run() -> bool {
    let dir = repo_root().join("web").join("e2e");
    match check_dir(&dir) {
        Ok(problems) if problems.is_empty() => {
            println!("check-e2e-imports: ok");
            true
        }
        Ok(problems) => {
            for p in problems {
                eprintln!("check-e2e-imports: {p}");
            }
            false
        }
        Err(e) => {
            eprintln!("check-e2e-imports: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MESSAGE: &str =
        "import test from './helpers', not '@playwright/test' (each worker has its own core)";

    fn flagged_lines(text: &str) -> Vec<String> {
        check("foo.spec.ts", text)
    }

    fn one(line: usize) -> Vec<String> {
        vec![format!("web/e2e/foo.spec.ts:{line}: {MESSAGE}")]
    }

    #[test]
    fn flags_named_test_import() {
        let text = "import { mkdirSync } from 'node:fs'\n\
                    import { join } from 'node:path'\n\
                    import { expect, test, type Page } from '@playwright/test'\n\
                    test('x', async () => {})\n";
        assert_eq!(flagged_lines(text), one(3));
    }

    #[test]
    fn flags_renamed_test_import() {
        assert_eq!(
            flagged_lines("import { test as it } from '@playwright/test'\n"),
            one(1)
        );
        assert_eq!(
            flagged_lines("import { default as it } from '@playwright/test'\n"),
            one(1)
        );
    }

    #[test]
    fn flags_default_import() {
        assert_eq!(
            flagged_lines("import test from '@playwright/test'\n"),
            one(1)
        );
        assert_eq!(
            flagged_lines("import test, { expect } from \"@playwright/test\"\n"),
            one(1)
        );
    }

    #[test]
    fn flags_namespace_import() {
        assert_eq!(
            flagged_lines("import * as pw from '@playwright/test'\n"),
            one(1)
        );
        assert_eq!(
            flagged_lines("import base, * as pw from '@playwright/test'\n"),
            one(1)
        );
    }

    #[test]
    fn flags_multiline_import() {
        let text = "// header\n\nimport {\n  expect,\n  test,\n} from '@playwright/test'\n";
        assert_eq!(flagged_lines(text), one(3));
        let text = "import {\n  expect, // the assertions\n  test,\n  type Page,\n}\n  from '@playwright/test'\n";
        assert_eq!(flagged_lines(text), one(1));
    }

    #[test]
    fn flags_every_offending_statement() {
        let text = "import { test } from '@playwright/test'\n\
                    import * as pw from '@playwright/test'\n";
        assert_eq!(flagged_lines(text), [one(1), one(2)].concat());
    }

    #[test]
    fn allows_type_only_imports() {
        let text = "import type { Page } from '@playwright/test'\n\
                    import { type test, expect } from '@playwright/test'\n\
                    import type * as pw from '@playwright/test'\n\
                    async function f(b: import('@playwright/test').Browser) {}\n";
        assert_eq!(flagged_lines(text), Vec::<String>::new());
    }

    #[test]
    fn allows_test_from_helpers() {
        let text = "import { expect, type Page } from '@playwright/test'\n\
                    import { test, signIn } from './helpers'\n";
        assert_eq!(flagged_lines(text), Vec::<String>::new());
    }

    #[test]
    fn ignores_comments_and_other_modules() {
        let text = "// import { test } from '@playwright/test'\n\
                    /* import test from '@playwright/test' */\n\
                    import { test } from '@playwright/test-other'\n\
                    import '@playwright/test'\n\
                    const testing = 1\n";
        assert_eq!(flagged_lines(text), Vec::<String>::new());
    }

    #[test]
    fn checks_only_spec_files_of_the_folder() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let bad = "import { test } from '@playwright/test'\n";
        std::fs::write(dir.join("a.spec.ts"), bad).unwrap();
        std::fs::write(dir.join("helpers.ts"), bad).unwrap();
        std::fs::write(dir.join("sub").join("b.spec.ts"), bad).unwrap();
        assert_eq!(
            check_dir(dir).unwrap(),
            [format!("web/e2e/a.spec.ts:1: {MESSAGE}")]
        );
    }
}
