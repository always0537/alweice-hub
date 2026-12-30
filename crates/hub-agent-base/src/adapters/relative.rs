//! An agent may report a path of another OS, and mix `\` and `/` even within one call.

fn segments(path: &str) -> impl Iterator<Item = &str> {
    path.split(['\\', '/'])
        .filter(|s| !s.is_empty() && *s != ".")
}

fn same_segment(a: &str, b: &str) -> bool {
    a == b || (a.ends_with(':') && a.eq_ignore_ascii_case(b))
}

pub fn relative_to(path: &str, cwd: &str) -> Option<String> {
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
