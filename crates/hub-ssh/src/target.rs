use crate::SshError;

#[cfg(test)]
mod tests;

/// Where to connect, as the user typed it: a `Host` of their ssh config (`dev-box`) or
/// `[user@]host[:port]`, with an IPv6 address in brackets (`user@[fe80::1]:22`). `host` never
/// holds the brackets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: Option<u16>,
    pub user: Option<String>,
}

impl Target {
    /// The destination argument for `ssh`: the host alone (so a config `Host` applies), or
    /// `ssh://user@host:port` when there is a user or a port. Every part was checked by
    /// [`parse_target`], and none can start with `-`, so ssh never reads it as an option.
    pub fn destination(&self) -> String {
        if self.user.is_none() && self.port.is_none() {
            return self.host.clone();
        }
        let mut out = String::from("ssh://");
        if let Some(user) = &self.user {
            out.push_str(user);
            out.push('@');
        }
        if self.host.contains(':') {
            out.push('[');
            out.push_str(&self.host);
            out.push(']');
        } else {
            out.push_str(&self.host);
        }
        if let Some(port) = self.port {
            out.push(':');
            out.push_str(&port.to_string());
        }
        out
    }
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
}

fn is_v6_char(c: char) -> bool {
    c.is_ascii_hexdigit() || matches!(c, ':' | '.' | '%')
}

fn parse_port(raw: &str) -> Result<u16, SshError> {
    if raw.is_empty() || !raw.chars().all(|c| c.is_ascii_digit()) {
        return Err(SshError::InvalidTarget);
    }
    match raw.parse::<u16>() {
        Ok(0) | Err(_) => Err(SshError::InvalidTarget),
        Ok(port) => Ok(port),
    }
}

/// Reads a target the user typed; see [`Target`]. Anything else is
/// [`SshError::InvalidTarget`]: blanks or control characters anywhere, a leading `-`, an empty
/// user or host, other characters in them, an unclosed `[`, a port outside 1..=65535.
pub fn parse_target(raw: &str) -> Result<Target, SshError> {
    let raw = raw.trim();
    if raw.is_empty()
        || raw.starts_with('-')
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(SshError::InvalidTarget);
    }
    let (user, rest) = match raw.split_once('@') {
        Some((user, rest)) => {
            if user.is_empty() || !user.chars().all(is_name_char) {
                return Err(SshError::InvalidTarget);
            }
            (Some(user.to_string()), rest)
        }
        None => (None, raw),
    };
    let (host, port) = if let Some(inner) = rest.strip_prefix('[') {
        let (host, after) = inner.split_once(']').ok_or(SshError::InvalidTarget)?;
        if host.is_empty() || !host.chars().all(is_v6_char) {
            return Err(SshError::InvalidTarget);
        }
        let port = match after {
            "" => None,
            _ => Some(parse_port(
                after.strip_prefix(':').ok_or(SshError::InvalidTarget)?,
            )?),
        };
        (host, port)
    } else {
        let (host, port) = match rest.split_once(':') {
            Some((host, port)) => (host, Some(parse_port(port)?)),
            None => (rest, None),
        };
        if host.is_empty() || host.starts_with('-') || !host.chars().all(is_name_char) {
            return Err(SshError::InvalidTarget);
        }
        (host, port)
    };
    Ok(Target {
        host: host.to_string(),
        port,
        user,
    })
}
