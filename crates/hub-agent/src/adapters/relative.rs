//! Paths relative to a working folder, compared as text: an agent may report a path written
//! for another OS than the one Hub runs on.

/// The segments of a path, `\` and `/` alike (agents mix them, even within one call).
fn segments(path: &str) -> impl Iterator<Item = &str> {
    path.split(['\\', '/'])
        .filter(|s| !s.is_empty() && *s != ".")
}

/// Whether two segments are the same; a drive (`C:`) in either case.
fn same_segment(a: &str, b: &str) -> bool {
    a == b || (a.ends_with(':') && a.eq_ignore_ascii_case(b))
}

/// `path` relative to the folder `cwd`, joined with `/`, when it is inside it; `None`
/// otherwise (and for `cwd` itself).
pub(crate) fn relative_to(path: &str, cwd: &str) -> Option<String> {
    let mut rest = segments(path);
    let mut base = segments(cwd).peekable();
    base.peek()?;
    for segment in base {
        if !same_segment(rest.next()?, segment) {
            return None;
        }
    }
    let rest: Vec<&str> = rest.collect();
    (!rest.is_empty()).then(|| rest.join("/"))
}

#[cfg(test)]
mod tests;
