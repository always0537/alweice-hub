use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RowKind {
    Gap,
    Ctx,
    Del,
    Add,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Row {
    kind: RowKind,
    text: String,
    #[serde(flatten)]
    numbers: Option<Numbers>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
struct Numbers {
    old: Option<u64>,
    new: Option<u64>,
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

struct Hunk {
    old: u64,
    new: u64,
    old_left: u64,
    new_left: u64,
}

impl Hunk {
    fn parse(header: &str) -> Option<Hunk> {
        let ranges = header.strip_prefix("@@ -")?;
        let (old, rest) = ranges.split_once(" +")?;
        let (new, _) = rest.split_once(" @@")?;
        let range = |range: &str| {
            let (start, count) = range.split_once(',').unwrap_or((range, "1"));
            Some((start.parse().ok()?, count.parse().ok()?))
        };
        let ((old, old_left), (new, new_left)) = (range(old)?, range(new)?);
        Some(Hunk {
            old,
            new,
            old_left,
            new_left,
        })
    }

    fn is_over(&self) -> bool {
        self.old_left == 0 && self.new_left == 0
    }

    fn row(&mut self, line: &[u8]) -> Option<Row> {
        let (kind, rest) = match line.split_first() {
            Some((b'+', rest)) => (RowKind::Add, rest),
            Some((b'-', rest)) => (RowKind::Del, rest),
            Some((b'\\', _)) => return None,
            Some((_, rest)) => (RowKind::Ctx, rest),
            None => (RowKind::Ctx, line),
        };
        let next = |number: &mut u64, left: &mut u64| {
            let this = *number;
            *number += 1;
            *left = left.saturating_sub(1);
            this
        };
        let old = (kind != RowKind::Add).then(|| next(&mut self.old, &mut self.old_left));
        let new = (kind != RowKind::Del).then(|| next(&mut self.new, &mut self.new_left));
        Some(Row {
            kind,
            text: text(rest),
            numbers: Some(Numbers { old, new }),
        })
    }
}

pub(crate) fn rows_of_new_file(lines: &[&[u8]]) -> Vec<Row> {
    if lines.is_empty() {
        return Vec::new();
    }
    let count = match lines.len() {
        1 => String::new(),
        count => format!(",{count}"),
    };
    let gap = Row {
        kind: RowKind::Gap,
        text: format!("@@ -0,0 +1{count} @@"),
        numbers: None,
    };
    let added = (1..).zip(lines).map(|(number, line)| Row {
        kind: RowKind::Add,
        text: text(line),
        numbers: Some(Numbers {
            old: None,
            new: Some(number),
        }),
    });
    std::iter::once(gap).chain(added).collect()
}

pub(crate) fn rows_of(patch: &[u8], path: &str, from: Option<&str>) -> Vec<Row> {
    let new_name = name_in_header("b/", path);
    let old_names = [Some(path), from].map(|name| name.map(|name| name_in_header("a/", name)));
    let mut rows = Vec::new();
    let mut hunk: Option<Hunk> = None;
    let (mut was_asked_for, mut is_asked_for) = (false, false);
    for line in patch.split(|b| *b == b'\n') {
        if let Some(open) = hunk.as_mut().filter(|hunk| !hunk.is_over()) {
            rows.extend(open.row(line).filter(|_| is_asked_for));
            continue;
        }
        let line = text(line);
        if let Some(name) = line.strip_prefix("--- ") {
            let name = name.strip_suffix('\t').unwrap_or(name);
            was_asked_for = old_names.iter().flatten().any(|old| old == name);
        } else if let Some(name) = line.strip_prefix("+++ ") {
            let name = name.strip_suffix('\t').unwrap_or(name);
            is_asked_for = name == new_name || (name == "/dev/null" && was_asked_for);
        } else if let Some(opened) = Hunk::parse(&line) {
            hunk = Some(opened);
            if is_asked_for {
                rows.push(Row {
                    kind: RowKind::Gap,
                    text: line,
                    numbers: None,
                });
            }
        }
    }
    rows
}

fn name_in_header(prefix: &str, name: &str) -> String {
    let is_quoted = |c: char| c == '"' || c == '\\' || c.is_ascii_control();
    if !name.contains(is_quoted) {
        return format!("{prefix}{name}");
    }
    let escaped = name.chars().map(|c| match c {
        '"' | '\\' => format!("\\{c}"),
        '\u{7}' => "\\a".to_string(),
        '\u{8}' => "\\b".to_string(),
        '\t' => "\\t".to_string(),
        '\n' => "\\n".to_string(),
        '\u{b}' => "\\v".to_string(),
        '\u{c}' => "\\f".to_string(),
        '\r' => "\\r".to_string(),
        c if c.is_ascii_control() => format!("\\{:03o}", u32::from(c)),
        c => c.to_string(),
    });
    format!("\"{prefix}{}\"", escaped.collect::<String>())
}

#[cfg(test)]
mod tests;
