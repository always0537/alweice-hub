//! The addresses marketplaces and plugins are downloaded from: which ones are taken, and which
//! spellings are the same repository.

/// Where a repository is downloaded from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    /// What git is given. It never holds a password, nor the user name of an `https` address,
    /// where people put tokens.
    pub url: String,
    /// The same for every spelling of one repository: `github.com/owner/repo`.
    pub key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressError {
    /// Not an address the Hub downloads from.
    Bad,
    /// There is a password in it.
    HasSecret,
}

/// `raw` as an address: `owner/repo` (on GitHub), `https://…`, `ssh://…` or `user@host:path`.
/// Builds with `test-hooks` also take `file://…`.
pub fn parse(raw: &str) -> Result<Address, AddressError> {
    parse_with(raw, cfg!(feature = "test-hooks"))
}

fn parse_with(raw: &str, allow_file: bool) -> Result<Address, AddressError> {
    let not_allowed =
        |c: char| c.is_whitespace() || c.is_control() || matches!(c, '\\' | '?' | '#');
    if raw.starts_with('-') || raw.contains(not_allowed) {
        return Err(AddressError::Bad);
    }
    if let Some((scheme, rest)) = raw.split_once("://") {
        return match scheme.to_ascii_lowercase().as_str() {
            "https" => with_scheme("https", "443", rest),
            "ssh" => with_scheme("ssh", "22", rest),
            "file" if allow_file => {
                let path = rest.trim_end_matches('/');
                if path.is_empty() {
                    return Err(AddressError::Bad);
                }
                Ok(Address {
                    url: format!("file://{path}"),
                    key: format!("file://{}", path.strip_suffix(".git").unwrap_or(path)),
                })
            }
            _ => Err(AddressError::Bad),
        };
    }
    match raw.split_once('@') {
        Some((user, rest)) => with_user(user, rest),
        None => on_github(raw),
    }
}

/// `owner/repo`, a repository on GitHub.
pub(super) fn on_github(raw: &str) -> Result<Address, AddressError> {
    let path = repo_path(raw)?;
    let (owner, repo) = path.key.split_once('/').ok_or(AddressError::Bad)?;
    // No dot in the owner: GitHub has none, and `.config/plugins` is a folder.
    let owner_ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    let repo_ok = |c: char| owner_ok(c) || c == '.';
    if !owner.chars().all(owner_ok) || !repo.chars().all(repo_ok) {
        return Err(AddressError::Bad);
    }
    Ok(Address {
        url: format!("https://github.com/{owner}/{repo}.git"),
        key: format!("github.com/{owner}/{repo}"),
    })
}

/// `rest` is what comes after `<scheme>://`.
fn with_scheme(scheme: &str, default_port: &str, rest: &str) -> Result<Address, AddressError> {
    let (authority, path) = rest.split_once('/').ok_or(AddressError::Bad)?;
    let (user, host_port) = match authority.rsplit_once('@') {
        Some((user, host_port)) => (Some(user), host_port),
        None => (None, authority),
    };
    if user.is_some_and(|user| user.contains(':')) {
        return Err(AddressError::HasSecret);
    }
    let (host, port) = match host_port.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (host_port, None),
    };
    let host = host_name(host)?;
    let port_ok = |port: &str| {
        port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|port| port != 0)
    };
    if !port.is_none_or(port_ok) {
        return Err(AddressError::Bad);
    }
    let path = repo_path(path)?;

    let user = match user {
        Some(user) if scheme == "ssh" => {
            check_user(user)?;
            format!("{user}@")
        }
        _ => String::new(),
    };
    let shown = |port: Option<&str>| port.map(|port| format!(":{port}")).unwrap_or_default();
    Ok(Address {
        url: format!("{scheme}://{user}{host}{}/{}", shown(port), path.url),
        key: format!(
            "{host}{}/{}",
            shown(port.filter(|port| *port != default_port)),
            path.key
        ),
    })
}

/// `user@host:path`, the way ssh is written without a scheme.
fn with_user(user: &str, rest: &str) -> Result<Address, AddressError> {
    if user.contains(':') && !user.contains('/') {
        return Err(AddressError::HasSecret);
    }
    check_user(user)?;
    let (host, path) = rest.split_once(':').ok_or(AddressError::Bad)?;
    let host = host_name(host)?;
    // From the root of the machine, not from the user's home: two different folders to git.
    let slash = if path.starts_with('/') { "/" } else { "" };
    let path = repo_path(path.strip_prefix('/').unwrap_or(path))?;
    Ok(Address {
        url: format!("{user}@{host}:{slash}{}", path.url),
        key: format!("{host}/{}", path.key),
    })
}

/// ssh would take a user or a host that starts with `-` as an option.
fn check_user(user: &str) -> Result<(), AddressError> {
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    if user.is_empty() || user.starts_with('-') || !user.chars().all(ok) {
        return Err(AddressError::Bad);
    }
    Ok(())
}

/// `host` in lower case.
fn host_name(host: &str) -> Result<String, AddressError> {
    let ok = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    if host.is_empty() || host.starts_with(['-', '.']) || !host.chars().all(ok) {
        return Err(AddressError::Bad);
    }
    Ok(host.to_ascii_lowercase())
}

struct RepoPath<'a> {
    /// As it was written, without slashes at the end.
    url: &'a str,
    /// Without `.git` too.
    key: &'a str,
}

fn repo_path(raw: &str) -> Result<RepoPath<'_>, AddressError> {
    let url = raw.trim_end_matches('/');
    let key = url.strip_suffix(".git").unwrap_or(url);
    let part_ok = |part: &str| !matches!(part, "" | "." | "..");
    if key.starts_with('-') || !key.split('/').all(part_ok) {
        return Err(AddressError::Bad);
    }
    Ok(RepoPath { url, key })
}

#[cfg(test)]
mod tests;
