use std::path::Path;

#[cfg(test)]
mod tests;

/// The `Host` names of an ssh config, in order, each once. A `Host` line with a pattern (`*`,
/// `?`, `!`) anywhere is skipped as a whole: it does not name one machine. `Include`d files are
/// not read, and `Match` blocks are ignored.
pub(crate) fn parse_hosts(text: &str) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let split = line
            .find(|c: char| c.is_whitespace() || c == '=')
            .unwrap_or(line.len());
        let (keyword, rest) = line.split_at(split);
        if !keyword.eq_ignore_ascii_case("host") {
            continue;
        }
        let rest = rest.trim_start();
        let rest = rest.strip_prefix('=').unwrap_or(rest);
        let names: Vec<&str> = rest
            .split_whitespace()
            .map(|n| n.trim_matches('"'))
            .filter(|n| !n.is_empty())
            .collect();
        if names.iter().any(|n| n.contains(['*', '?', '!'])) {
            continue;
        }
        for name in names {
            if !hosts.iter().any(|h| h == name) {
                hosts.push(name.to_string());
            }
        }
    }
    hosts
}

/// [`parse_hosts`] of the file; nothing when it cannot be read.
pub(crate) fn read_hosts(path: &Path) -> Vec<String> {
    match std::fs::read(path) {
        Ok(bytes) => parse_hosts(&String::from_utf8_lossy(&bytes)),
        Err(_) => Vec::new(),
    }
}
