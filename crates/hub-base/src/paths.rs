//! What each API path is held to: how large a body may be, whether it takes a streamed upload,
//! whether a request for it is passed on to another machine, and the policy its content gets.
//! A path without a rule takes [`BODY_LIMIT`], is no upload and is passed on.

use std::sync::Arc;

use axum::http::HeaderValue;

/// The largest request body accepted, but for the paths a rule gives more.
pub const BODY_LIMIT: usize = 64 * 1024;

pub const MAX_TEXT: usize = 64 * 1024;

/// The largest request body where a message of an agent comes in, whose 64 KB may take six times
/// as much in JSON, and where an agent's whole prompt does.
pub const MESSAGE_BODY_LIMIT: usize = 1024 * 1024;

/// Which paths a rule is for; always the whole path (`/api/...`).
#[derive(Debug, Clone, Copy)]
pub enum PathMatch {
    Exact(&'static str),
    /// Any path that starts with this text, wherever its segments end.
    Prefix(&'static str),
    /// The same segments, no more and no fewer; `*` stands for any one, an empty one too.
    Segments(&'static [&'static str]),
    /// As `Segments`, with any more after them.
    SegmentsThenAny(&'static [&'static str]),
    /// Starts with the first and ends with the second, whatever is between.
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

/// How many segments `path` has after those of `pattern`; `None` when it does not begin with them.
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
    /// Whether a request for the same path of another machine may be as large.
    pub forwarded: bool,
}

/// Whether a path takes a streamed upload, held to no body limit here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upload {
    No,
    /// On this machine only.
    Local,
    LocalAndForwarded,
}

/// Whether a request for the path of another machine is passed on; the later, the stricter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Forward {
    Allowed,
    /// Only for a browser signed in here.
    BrowserOnly,
    Refused,
}

#[derive(Debug, Clone, Copy)]
pub struct PathRule {
    pub path: PathMatch,
    pub limit: Option<Limit>,
    /// The content policy, by the request's `Host`.
    pub policy: Option<fn(&str) -> HeaderValue>,
    pub upload: Upload,
    pub forward: Forward,
}

impl PathRule {
    /// A rule that changes nothing yet.
    pub const fn new(path: PathMatch) -> PathRule {
        PathRule {
            path,
            limit: None,
            policy: None,
            upload: Upload::No,
            forward: Forward::Allowed,
        }
    }
}

/// Every rule. More than one may be for a path; each question below says which counts.
#[derive(Debug, Clone)]
pub struct PathRules(Arc<[PathRule]>);

impl PathRules {
    pub fn new(rules: Vec<PathRule>) -> PathRules {
        PathRules(rules.into())
    }

    fn of<'a>(&'a self, path: &'a str) -> impl Iterator<Item = &'a PathRule> {
        self.0.iter().filter(move |rule| rule.path.matches(path))
    }

    /// The most bytes a body for `path` (not decoded) may have: the largest of its rules.
    /// `forwarded`: the path is another machine's.
    pub fn limit_of(&self, path: &str, forwarded: bool) -> usize {
        self.of(path)
            .filter_map(|rule| rule.limit)
            .filter(|limit| limit.forwarded || !forwarded)
            .map(|limit| limit.bytes)
            .max()
            .unwrap_or(BODY_LIMIT)
    }

    /// [`PathRules::limit_of`] the path of a request to this core, which may be for another
    /// machine.
    pub fn limit_of_request(&self, path: &str) -> usize {
        match raw_rest(path) {
            Some(rest) => self.limit_of(&format!("/api/{rest}"), true),
            None => self.limit_of(path, false),
        }
    }

    /// The policy of `path` (decoded) for a browser that asks at `host`: its first rule with one.
    pub fn policy_of(&self, path: &str, host: &str) -> Option<HeaderValue> {
        self.of(path)
            .find_map(|rule| rule.policy)
            .map(|policy| policy(host))
    }

    /// Whether `path` takes a streamed upload by any of its rules. `forwarded`: the path is
    /// another machine's.
    pub fn is_upload(&self, path: &str, forwarded: bool) -> bool {
        self.of(path).any(|rule| match rule.upload {
            Upload::No => false,
            Upload::Local => !forwarded,
            Upload::LocalAndForwarded => true,
        })
    }

    /// Whether `path` of another machine is passed on: the strictest of its rules.
    pub fn forward_of(&self, path: &str) -> Forward {
        self.of(path)
            .map(|rule| rule.forward)
            .max()
            .unwrap_or(Forward::Allowed)
    }
}

/// `<rest>` as the client sent it (not decoded): `/api/machines/<id>/api/<rest>`.
pub fn raw_rest(path: &str) -> Option<&str> {
    let after = path.strip_prefix("/api/machines/")?;
    let (_, rest) = after.split_once('/')?;
    rest.strip_prefix("api/")
}
