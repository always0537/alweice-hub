use crate::reader::{Reader, Unreadable};
use crate::status::Status;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Ref {
    name: String,
    commit: String,
}

struct Upstream {
    name: String,
    remote: String,
}

pub(crate) struct Compared {
    pub(crate) remote: Option<String>,
    main: Option<Ref>,
    pub(crate) target: Option<String>,
    is_on_main: bool,
    pushed: Option<Ref>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unpushed {
    pub(crate) ahead: Option<u64>,
    pub(crate) behind: Option<u64>,
}

async fn upstream_of(git: &Reader, branch: &str) -> Result<Option<Upstream>, Unreadable> {
    let format = "--format=%(upstream)%00%(upstream:remotename)";
    let branch = format!("refs/heads/{branch}");
    let read = git.read_text(&["for-each-ref", format, &branch]).await?;
    let upstream = read.split_once('\0').map(|(name, remote)| Upstream {
        name: name.to_string(),
        remote: remote.to_string(),
    });
    Ok(upstream)
}

async fn remote_with(
    git: &Reader,
    upstream: Option<&Upstream>,
) -> Result<Option<String>, Unreadable> {
    let read = git.read_text(&["remote"]).await?;
    let remotes: Vec<&str> = read.lines().map(str::trim).collect();
    let named = |name: &str| remotes.iter().find(|remote| **remote == name);
    let remote = upstream
        .and_then(|upstream| named(&upstream.remote))
        .or_else(|| named("origin"))
        .or(match &remotes[..] {
            [only] => Some(only),
            _ => None,
        });
    Ok(remote.map(|remote| remote.to_string()))
}

async fn upstream_and_remote(
    git: &Reader,
    branch: Option<&str>,
) -> Result<(Option<Upstream>, Option<String>), Unreadable> {
    let upstream = match branch {
        Some(branch) => upstream_of(git, branch).await?,
        None => None,
    };
    let remote = remote_with(git, upstream.as_ref()).await?;
    Ok((upstream, remote))
}

pub(crate) async fn remote(git: &Reader) -> Result<Option<String>, Unreadable> {
    let branch = git.read_text(&["branch", "--show-current"]).await?;
    let branch = Some(&*branch).filter(|branch| !branch.is_empty());
    Ok(upstream_and_remote(git, branch).await?.1)
}

pub(crate) async fn read(git: &Reader, branch: Option<&str>) -> Result<Compared, Unreadable> {
    let (upstream, remote) = upstream_and_remote(git, branch).await?;
    let place = match &remote {
        Some(remote) => format!("refs/remotes/{remote}/"),
        None => "refs/heads/".to_string(),
    };
    let default = remote.is_some().then(|| format!("{place}HEAD"));
    let same_name = remote
        .as_ref()
        .and(branch)
        .map(|branch| format!("{place}{branch}"));
    let upstream = upstream.map(|upstream| upstream.name);
    let upstream = upstream.filter(|name| name.starts_with("refs/remotes/"));
    let usual = ["main", "master"].map(|name| format!("{place}{name}"));

    let format = "--format=%(refname)%00%(objectname)%00%(symref)";
    let mut args = vec!["for-each-ref", format];
    let optional = [&default, &same_name, &upstream];
    args.extend(optional.into_iter().flatten().map(String::as_str));
    args.extend(usual.iter().map(String::as_str));
    let read = git.read_text(&args).await?;
    let refs: Vec<Vec<&str>> = read
        .lines()
        .map(|line| line.split('\0').collect())
        .collect();
    let find = |wanted: &String| {
        refs.iter().find_map(|fields| match fields[..] {
            [name, commit, leads_to] if name == wanted => Some(Ref {
                name: match leads_to {
                    "" => name.to_string(),
                    other => other.to_string(),
                },
                commit: commit.to_string(),
            }),
            _ => None,
        })
    };

    let main = default
        .as_ref()
        .and_then(find)
        .filter(|main| main.name.starts_with(&place) && !main.name.ends_with("/HEAD"))
        .or_else(|| usual.iter().find_map(find));
    let target = main
        .as_ref()
        .map(|main| main.name[place.len()..].to_string());
    let is_on_main = branch.is_some() && branch == target.as_deref();
    let pushed = upstream
        .as_ref()
        .and_then(find)
        .filter(|upstream| is_on_main || Some(upstream) != main.as_ref())
        .or_else(|| same_name.as_ref().and_then(find));
    Ok(Compared {
        remote,
        main,
        target,
        is_on_main,
        pushed,
    })
}

impl Compared {
    pub(crate) async fn base_of(
        &self,
        git: &Reader,
        head: &str,
    ) -> Result<Option<String>, Unreadable> {
        let other = if self.is_on_main {
            &self.pushed
        } else {
            &self.main
        };
        match other {
            Some(other) => git.merge_base(&other.commit, head).await,
            None => Ok(None),
        }
    }

    pub(crate) async fn unpushed(
        &self,
        git: &Reader,
        status: &Status,
    ) -> Result<Unpushed, Unreadable> {
        let (Some(head), Some(_)) = (&status.head, &status.branch) else {
            return Ok(Unpushed::default());
        };
        let unexpected = || Unreadable("Unexpected output from git rev-list".to_string());
        let number = |text: &str| text.parse().map(Some).map_err(|_| unexpected());
        if let Some(pushed) = &self.pushed {
            let range = format!("{}...{head}", pushed.commit);
            let args = ["rev-list", "--left-right", "--count", &range, "--"];
            let read = git.read_text(&args).await?;
            let (behind, ahead) = read.split_once('\t').ok_or_else(unexpected)?;
            return Ok(Unpushed {
                ahead: number(ahead)?,
                behind: number(behind)?,
            });
        }
        let Some(main) = &self.main else {
            return Ok(Unpushed::default());
        };
        let range = format!("{}..{head}", main.commit);
        let read = git
            .read_text(&["rev-list", "--count", &range, "--"])
            .await?;
        Ok(Unpushed {
            ahead: number(&read)?,
            behind: None,
        })
    }
}

#[cfg(test)]
mod tests;
