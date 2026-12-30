use crate::reader::{Output, Reader, Unreadable};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Change {
    Modified,
    Added,
    Deleted,
    Renamed,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Tracked {
    pub(crate) path: String,
    pub(crate) from: Option<String>,
    pub(crate) change: Change,
    pub(crate) is_conflicted: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Status {
    pub(crate) head: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) tracked: Vec<Tracked>,
    pub(crate) untracked: Vec<String>,
    pub(crate) is_cut: bool,
}

pub(crate) async fn read(git: &Reader) -> Result<Status, Unreadable> {
    let args = [
        "status",
        "--porcelain=v2",
        "--branch",
        "--no-ahead-behind",
        "-z",
        "--untracked-files=all",
        "--find-renames",
    ];
    parse(&git.read(&args).await?)
        .ok_or_else(|| Unreadable("Unexpected output from git status".to_string()))
}

fn parse(output: &Output) -> Option<Status> {
    let mut status = Status {
        is_cut: output.is_cut,
        ..Status::default()
    };
    let mut records = output.whole_records();
    while let Some(record) = records.next() {
        let (kind, rest) = record.split_once(' ')?;
        match kind {
            "#" => match rest.split_once(' ')? {
                ("branch.oid", oid) => status.head = (oid != "(initial)").then(|| oid.into()),
                ("branch.head", name) => {
                    status.branch = (name != "(detached)").then(|| name.into())
                }
                _ => {}
            },
            "1" => status.tracked.push(Tracked {
                path: rest.splitn(8, ' ').nth(7)?.to_string(),
                from: None,
                change: change_from_head(rest)?,
                is_conflicted: false,
            }),
            "2" => {
                let Some(from) = records.next() else { break };
                let mut fields = rest.splitn(9, ' ').skip(7);
                let is_copy = fields.next()?.starts_with('C');
                status.tracked.push(Tracked {
                    path: fields.next()?.to_string(),
                    from: (!is_copy).then_some(from),
                    change: if is_copy {
                        Change::Added
                    } else {
                        Change::Renamed
                    },
                    is_conflicted: false,
                });
            }
            "u" => status.tracked.push(Tracked {
                path: rest.splitn(10, ' ').nth(9)?.to_string(),
                from: None,
                change: Change::Modified,
                is_conflicted: true,
            }),
            "?" => status.untracked.push(rest.to_string()),
            _ => {}
        }
    }
    Some(status)
}

fn change_from_head(record: &str) -> Option<Change> {
    let mut letters = record.chars();
    let (index, work_tree) = (letters.next()?, letters.next()?);
    Some(match (index, work_tree) {
        (_, 'D') | ('D', '.') => Change::Deleted,
        ('A', _) | ('.', 'A') => Change::Added,
        _ => Change::Modified,
    })
}

#[cfg(test)]
mod tests;
