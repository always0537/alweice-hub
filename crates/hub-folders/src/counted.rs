use std::collections::HashMap;

use crate::reader::{Output, Reader, Unreadable};
use crate::status::Change;

pub(crate) const DIFF: [&str; 6] = [
    "diff",
    "--no-ext-diff",
    "--no-textconv",
    "--no-relative",
    "--no-color",
    "-M",
];

const SUBMODULE_MODE: &str = "160000";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Lines {
    pub(crate) added: Option<u64>,
    pub(crate) removed: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Counted {
    pub(crate) path: String,
    pub(crate) from: Option<String>,
    pub(crate) change: Change,
    pub(crate) is_submodule: bool,
    pub(crate) lines: Lines,
}

#[derive(Debug, Default)]
pub(crate) struct AllCounted {
    pub(crate) files: Vec<Counted>,
    pub(crate) is_cut: bool,
}

pub(crate) async fn read(
    git: &Reader,
    between: &[&str],
    only: &[String],
) -> Result<AllCounted, Unreadable> {
    let mut args = DIFF.to_vec();
    args.extend(["--raw", "--numstat", "-z"]);
    args.extend(between);
    args.push("--");
    args.extend(only.iter().map(String::as_str));
    let output = git.read(&args).await?;
    parse(&output).ok_or_else(|| Unreadable("Unexpected output from git diff".to_string()))
}

fn parse(output: &Output) -> Option<AllCounted> {
    let mut files = Vec::new();
    let mut lines_of = HashMap::new();
    let mut records = output.whole_records();
    while let Some(record) = records.next() {
        if let Some(raw) = record.strip_prefix(':') {
            let fields: Vec<&str> = raw.split(' ').collect();
            let [old_mode, new_mode, _, _, letter] = fields[..] else {
                return None;
            };
            let Some(first) = records.next() else { break };
            let (from, path) = if letter.starts_with('R') {
                let Some(path) = records.next() else { break };
                (Some(first), path)
            } else {
                (None, first)
            };
            files.push(Counted {
                path,
                from,
                change: match letter.chars().next()? {
                    'A' => Change::Added,
                    'D' => Change::Deleted,
                    'R' => Change::Renamed,
                    _ => Change::Modified,
                },
                is_submodule: [old_mode, new_mode].contains(&SUBMODULE_MODE),
                lines: Lines::default(),
            });
        } else {
            let mut fields = record.splitn(3, '\t');
            let (added, removed) = (fields.next()?, fields.next()?);
            let lines = Lines {
                added: added.parse().ok(),
                removed: removed.parse().ok(),
            };
            let path = match fields.next()? {
                "" => match records.nth(1) {
                    Some(path) => path,
                    None => break,
                },
                path => path.to_string(),
            };
            lines_of.insert(path, lines);
        }
    }
    let differs = |file: &Counted| lines_of.contains_key(&file.path);
    files.retain(|file| output.is_cut || differs(file));
    for file in files.iter_mut().filter(|file| !file.is_submodule) {
        file.lines = lines_of.get(&file.path).copied().unwrap_or_default();
    }
    Some(AllCounted {
        files,
        is_cut: output.is_cut,
    })
}

#[cfg(test)]
mod tests;
