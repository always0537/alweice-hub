//! Folder paths typed by a user: what counts as absolute, and one spelling per folder. Purely
//! textual (the file system is never asked), so both styles are tested on every OS.

use std::fmt;

/// The path is relative (or `~user`), so it cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotAbsolute;

impl fmt::Display for NotAbsolute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not an absolute path")
    }
}

impl std::error::Error for NotAbsolute {}

/// A build uses its own OS's style; the tests here use both.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Style {
    /// `X:\…` and `\\server\share\…`; `/` means `\`; case does not matter.
    Windows,
    /// `/…`; case matters.
    Unix,
}

impl Style {
    fn sep(self) -> char {
        match self {
            Style::Windows => '\\',
            Style::Unix => '/',
        }
    }

    fn unify(self, s: &str) -> String {
        match self {
            Style::Windows => s.replace('/', "\\"),
            Style::Unix => s.to_string(),
        }
    }
}

/// Expands a leading `~` (alone or followed by a separator) to `home`.
fn expand_home(raw: &str, home: &str, style: Style) -> String {
    let sep = style.sep();
    match raw.strip_prefix('~') {
        Some("") => home.to_string(),
        Some(rest) if rest.starts_with(sep) => format!("{home}{rest}"),
        _ => raw.to_string(),
    }
}

/// Splits an absolute path into its root (`C:\`, `\\server\share\` or `/`) and the rest.
fn split_root(path: &str, style: Style) -> Option<(String, &str)> {
    match style {
        Style::Unix => path.strip_prefix('/').map(|rest| ("/".to_string(), rest)),
        Style::Windows => {
            // `\\?\C:\…` and `\\?\UNC\server\share\…` are other spellings of `C:\…` and
            // `\\server\share\…`; device paths (`\\.\…`, `\\?\` with anything else) are not
            // folders a user picks.
            if let Some(verbatim) = path.strip_prefix("\\\\?\\") {
                return match verbatim.strip_prefix("UNC\\") {
                    Some(unc) => unc_root(unc),
                    None => drive_root(verbatim),
                };
            }
            if path.starts_with("\\\\.\\") {
                return None;
            }
            match path.strip_prefix("\\\\") {
                Some(unc) => unc_root(unc),
                None => drive_root(path),
            }
        }
    }
}

/// `server\share\rest` (after the leading `\\`) → (`\\server\share\`, `rest`).
fn unc_root(unc: &str) -> Option<(String, &str)> {
    let mut parts = unc.splitn(3, '\\');
    let server = parts.next().filter(|s| !s.is_empty())?;
    let share = parts.next().filter(|s| !s.is_empty())?;
    let rest = parts.next().unwrap_or("");
    Some((format!("\\\\{server}\\{share}\\"), rest))
}

/// `X:\rest` → (`X:\`, `rest`).
fn drive_root(path: &str) -> Option<(String, &str)> {
    let b = path.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' {
        return Some((path[..3].to_string(), &path[3..]));
    }
    None
}

/// The one spelling of `raw`: `~` expanded, Windows `/` turned into `\`, `.` and `..` resolved
/// (never above the root), no trailing separator except on a root.
pub(crate) fn normalize(raw: &str, home: &str, style: Style) -> Result<String, NotAbsolute> {
    let raw = style.unify(raw);
    let home = style.unify(home);
    let expanded = expand_home(&raw, &home, style);
    let (root, rest) = split_root(&expanded, style).ok_or(NotAbsolute)?;
    let sep = style.sep();
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split(sep) {
        let part = match (style, part) {
            (_, "." | "..") | (Style::Unix, _) => part,
            // Windows ignores trailing dots and spaces in a name: `.claude.` is `.claude`.
            (Style::Windows, p) => p.trim_end_matches(['.', ' ']),
        };
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    Ok(format!("{root}{}", parts.join(&sep.to_string())))
}

/// What two spellings of the same folder share, for finding duplicates: the normalized path,
/// lower-cased on Windows.
pub(crate) fn key(normalized: &str, style: Style) -> String {
    match style {
        Style::Windows => normalized.to_lowercase(),
        Style::Unix => normalized.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: Style = Style::Windows;
    const U: Style = Style::Unix;

    fn win(raw: &str) -> Result<String, NotAbsolute> {
        normalize(raw, r"C:\Users\x", W)
    }

    fn unix(raw: &str) -> Result<String, NotAbsolute> {
        normalize(raw, "/home/x", U)
    }

    #[test]
    fn windows_absolute_forms() {
        assert_eq!(win(r"C:\Users\x\.claude\").unwrap(), r"C:\Users\x\.claude");
        assert_eq!(win("C:/USERS/x/.claude").unwrap(), r"C:\USERS\x\.claude");
        assert_eq!(win(r"d:\").unwrap(), r"d:\");
        assert_eq!(win(r"\\srv\share\a\").unwrap(), r"\\srv\share\a");
        assert_eq!(win(r"\\srv\share").unwrap(), r"\\srv\share\");
        assert_eq!(win("//srv/share/a").unwrap(), r"\\srv\share\a");
    }

    #[test]
    fn windows_relative_forms() {
        for raw in [
            r"\foo", "C:foo", "foo", r".\foo", "", r"\\srv", r"\\srv\", "~user", r"~user\x",
            "1:\\x",
        ] {
            assert_eq!(win(raw), Err(NotAbsolute), "{raw:?}");
        }
    }

    #[test]
    fn windows_home_and_dots() {
        assert_eq!(win("~").unwrap(), r"C:\Users\x");
        assert_eq!(win("~/.claude").unwrap(), r"C:\Users\x\.claude");
        assert_eq!(win(r"~\.claude\").unwrap(), r"C:\Users\x\.claude");
        assert_eq!(win(r"C:\a\.\b\..\c").unwrap(), r"C:\a\c");
        assert_eq!(win(r"C:\..\..\a").unwrap(), r"C:\a");
        assert_eq!(win(r"\\srv\share\..\..\a").unwrap(), r"\\srv\share\a");
        assert_eq!(win(r"C:\a\\b").unwrap(), r"C:\a\b");
    }

    #[test]
    fn windows_verbatim_prefixes_are_the_plain_path() {
        assert_eq!(
            win(r"\\?\C:\Users\x\.claude").unwrap(),
            r"C:\Users\x\.claude"
        );
        assert_eq!(win(r"\\?\UNC\srv\share\a").unwrap(), r"\\srv\share\a");
        for raw in [r"\\.\C:\x", r"\\?\Volume{1}\x", r"\\?\", r"\\?\UNC\srv"] {
            assert_eq!(win(raw), Err(NotAbsolute), "{raw:?}");
        }
    }

    #[test]
    fn windows_ignores_trailing_dots_and_spaces() {
        assert_eq!(win(r"C:\Users\x\.claude.").unwrap(), r"C:\Users\x\.claude");
        assert_eq!(win(r"C:\Users\x\.claude  ").unwrap(), r"C:\Users\x\.claude");
        assert_eq!(win(r"C:\a. .\b").unwrap(), r"C:\a\b");
        assert_eq!(win(r"C:\a\...\b").unwrap(), r"C:\a\b");
        assert_eq!(win(r"C:\a\b\..").unwrap(), r"C:\a");
        assert_eq!(unix("/a/b./c ").unwrap(), "/a/b./c ");
    }

    #[test]
    fn unix_forms() {
        assert_eq!(unix("/home/x/.claude/").unwrap(), "/home/x/.claude");
        assert_eq!(unix("/home/x/./.claude").unwrap(), "/home/x/.claude");
        assert_eq!(unix("/a/../b").unwrap(), "/b");
        assert_eq!(unix("/../..").unwrap(), "/");
        assert_eq!(unix("//a//b/").unwrap(), "/a/b");
        assert_eq!(unix("~").unwrap(), "/home/x");
        assert_eq!(unix("~/.claude/").unwrap(), "/home/x/.claude");
        for raw in ["a/../b", "foo", "./x", "", "~user", "~user/x", r"C:\x"] {
            assert_eq!(unix(raw), Err(NotAbsolute), "{raw:?}");
        }
    }

    #[test]
    fn unix_backslash_is_an_ordinary_character() {
        assert_eq!(unix(r"/a\b").unwrap(), r"/a\b");
    }

    #[test]
    fn keys() {
        assert_eq!(key(r"C:\Users\X\.Claude", W), r"c:\users\x\.claude");
        assert_eq!(key("/home/X/.Claude", U), "/home/X/.Claude");
    }
}
