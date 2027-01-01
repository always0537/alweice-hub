use std::sync::Arc;

use axum::http::HeaderValue;

#[cfg(test)]
mod tests;

pub const BODY_LIMIT: usize = 64 * 1024;

pub const MAX_TEXT: usize = 64 * 1024;

/// 64 KB of text may take six times as much in JSON.
pub const MESSAGE_BODY_LIMIT: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub enum PathMatch {
    Exact(&'static str),
    Prefix(&'static str),
    Segments(&'static [&'static str]),
    SegmentsThenAny(&'static [&'static str]),
    PrefixSuffix(&'static str, &'static str),
}

impl PathMatch {
    fn matches(&self, path: &str) -> bool {
        match self {
            PathMatch::Exact(p) => path == *p,
            PathMatch::Prefix(p) => path.starts_with(p),
            PathMatch::Segments(pattern) => segments_after(path, pattern) == Some(0),
            PathMatch::SegmentsThenAny(pattern) => segments_after(path, pattern).is_some(),
            PathMatch::PrefixSuffix(start, end) => path.starts_with(start) && path.ends_with(end),
        }
    }
}

fn segments_after(path: &str, pattern: &[&str]) -> Option<usize> {
    let mut segments = path.strip_prefix('/')?.split('/');
    for wanted in pattern {
        let segment = segments.next()?;
        if *wanted != "*" && *wanted != segment {
            return None;
        }
    }
    Some(segments.count())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    pub bytes: usize,
    pub forwarded: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upload {
    No,
    Local,
    LocalAndForwarded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Forward {
    Allowed,
    BrowserOnly,
    Refused,
}

#[derive(Debug, Clone, Copy)]
pub struct PathRule {
    pub path: PathMatch,
    pub limit: Option<Limit>,
    pub policy: Option<fn(&str) -> HeaderValue>,
    pub upload: Upload,
    pub forward: Forward,
    pub socket: bool,
    pub view_pass: bool,
}

impl PathRule {
    pub const fn new(path: PathMatch) -> PathRule {
        PathRule {
            path,
            limit: None,
            policy: None,
            upload: Upload::No,
            forward: Forward::Allowed,
            socket: false,
            view_pass: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PathRules(Arc<[PathRule]>);

impl PathRules {
    pub fn new(rules: Vec<PathRule>) -> PathRules {
        PathRules(rules.into())
    }

    fn of<'a>(&'a self, path: &'a str) -> impl Iterator<Item = &'a PathRule> {
        self.0.iter().filter(move |rule| rule.path.matches(path))
    }

    pub fn limit_of(&self, path: &str, forwarded: bool) -> usize {
        self.of(path)
            .filter_map(|rule| rule.limit)
            .filter(|limit| limit.forwarded || !forwarded)
            .map(|limit| limit.bytes)
            .max()
            .unwrap_or(BODY_LIMIT)
    }

    pub fn limit_of_request(&self, path: &str) -> usize {
        match raw_rest(path) {
            Some(rest) => self.limit_of(&format!("/api/{rest}"), true),
            None => self.limit_of(path, false),
        }
    }

    pub fn policy_of(&self, path: &str, host: &str) -> Option<HeaderValue> {
        self.of(path)
            .find_map(|rule| rule.policy)
            .map(|policy| policy(host))
    }

    pub fn is_upload(&self, path: &str, forwarded: bool) -> bool {
        self.of(path).any(|rule| match rule.upload {
            Upload::No => false,
            Upload::Local => !forwarded,
            Upload::LocalAndForwarded => true,
        })
    }

    pub fn forward_of(&self, path: &str) -> Forward {
        self.of(path)
            .map(|rule| rule.forward)
            .max()
            .unwrap_or(Forward::Allowed)
    }

    pub fn is_socket(&self, path: &str) -> bool {
        self.of(path).any(|rule| rule.socket)
    }

    pub fn takes_view_pass(&self, path: &str) -> bool {
        let marked = |path: &str| self.of(path).any(|rule| rule.view_pass);
        let forwarded = || {
            raw_rest(path).is_some_and(|rest| {
                !path.starts_with("/api/machines//") && marked(&format!("/api/{rest}"))
            })
        };
        marked(path) || forwarded()
    }
}

pub fn raw_rest(path: &str) -> Option<&str> {
    let after = path.strip_prefix("/api/machines/")?;
    let (_, rest) = after.split_once('/')?;
    rest.strip_prefix("api/")
}
