use std::collections::{BTreeMap, BTreeSet};
use std::iter::once;
use std::ops::Range;

use toml_edit::{Document, InlineTable, Item, Table, TableLike, Value};

use super::{Edited, changed_unsafely, eol_of, splice};
use crate::plugins::ProjectProblem;

const PLUGINS: &str = "plugins";
const ENABLED: &str = "enabled";

type Parsed<'a> = Document<&'a str>;

fn parse(text: &str) -> Result<Parsed<'_>, ProjectProblem> {
    let parsed = Document::parse(text).map_err(|_| ProjectProblem::Unreadable)?;
    match parsed.get(PLUGINS) {
        Some(plugins) if !plugins.is_table_like() => Err(ProjectProblem::Unreadable),
        _ => Ok(parsed),
    }
}

fn plugins<'a>(file: &'a Parsed<'_>) -> Option<&'a dyn TableLike> {
    file.get(PLUGINS)?.as_table_like()
}

pub fn set_tables(
    text: Option<&str>,
    ending: &str,
    wanted: &BTreeMap<String, bool>,
) -> Result<Edited, ProjectProblem> {
    let before = text.unwrap_or_default();
    let mut now = before.to_string();
    for (id, on) in wanted {
        now = set(&now, id, *on)?;
    }
    let extra: Vec<String> = {
        let file = parse(before)?;
        let ids = plugins(&file).into_iter().flat_map(|all| all.iter());
        let ids = ids.map(|(id, _)| id.to_string());
        ids.filter(|id| id.ends_with(ending) && !wanted.contains_key(id))
            .collect()
    };
    for id in &extra {
        now = remove(&now, id)?;
    }
    if now == before {
        return Ok(Edited::Same);
    }

    let rest = |text: &str| {
        let mut file: toml::Table = toml::from_str(text).map_err(|_| ProjectProblem::Unreadable)?;
        if let Some(plugins) = file.get_mut(PLUGINS).and_then(toml::Value::as_table_mut) {
            plugins.retain(|id, _| !id.ends_with(ending));
            if plugins.is_empty() {
                file.remove(PLUGINS);
            }
        }
        Ok(file)
    };
    let left = rest(&now)?;
    if left != rest(before)? {
        return Err(ProjectProblem::Unreadable);
    }
    if !extra.is_empty() && now.trim().is_empty() {
        return Ok(Edited::Gone);
    }
    Ok(Edited::To(now))
}

fn set(text: &str, id: &str, on: bool) -> Result<String, ProjectProblem> {
    let file = parse(text)?;
    let there = plugins(&file).and_then(|all| all.get(id));
    let value = there.and_then(|plugin| plugin.as_table_like()?.get(ENABLED));
    if let Some(value) = value {
        if value.as_bool() == Some(on) {
            return Ok(text.to_string());
        }
        let place = value.as_value().and_then(|value| value.span());
        let place = place.ok_or(ProjectProblem::Unreadable)?;
        return Ok(splice(text, place, &on.to_string()));
    }
    if there.is_some() {
        return add(&remove(text, id)?, id, on);
    }
    add(text, id, on)
}

fn add(text: &str, id: &str, on: bool) -> Result<String, ProjectProblem> {
    let file = parse(text)?;
    let key = serde_json::Value::from(id);
    if let Some(all) = file.get(PLUGINS).and_then(Item::as_inline_table) {
        // TOML lets nothing be added to one of these from outside.
        let place = all.span().ok_or(ProjectProblem::Unreadable)?;
        let new = format!("{key} = {{ {ENABLED} = {on} }}");
        return Ok(match last_end(all) {
            Some(end) => splice(text, end..end, &format!(", {new}")),
            None => splice(text, place, &format!("{{ {new} }}")),
        });
    }
    let header = format!("{PLUGINS}.{key}");
    Ok(add_table(text, &header, &format!("{ENABLED} = {on}")))
}

fn add_table(text: &str, header: &str, line: &str) -> String {
    let eol = eol_of(text);
    let mut now = text.to_string();
    let ends_line = text.is_empty() || text.ends_with('\n');
    if !ends_line {
        now += eol;
    }
    if !text.is_empty() {
        now += eol;
    }
    now += &format!("[{header}]{eol}{line}");
    if ends_line {
        now += eol;
    }
    now
}

fn last_end(table: &InlineTable) -> Option<usize> {
    table.iter().filter_map(|(_, value)| end_of(value)).max()
}

fn end_of(value: &Value) -> Option<usize> {
    // toml_edit gives a table made by a dotted key only the place of the key.
    match value.as_inline_table().filter(|table| table.is_dotted()) {
        Some(table) => last_end(table),
        None => value.span().map(|place| place.end),
    }
}

fn remove(text: &str, id: &str) -> Result<String, ProjectProblem> {
    let file = parse(text)?;
    if let Some(all) = file.get(PLUGINS).and_then(Item::as_inline_table) {
        return match all.len() {
            1 => {
                let mut places = Vec::new();
                find_values(file.as_table(), PLUGINS, &mut places)?;
                Ok(cut_all(text, places))
            }
            _ => cut_member(text, all, id),
        };
    }
    let Some(all) = file.get(PLUGINS).and_then(Item::as_table) else {
        return Ok(text.to_string());
    };
    let mut places = Vec::new();
    find_values(all, id, &mut places)?;
    if all.len() == 1 && has_header(all) {
        places.push(Place {
            range: all.span().ok_or(ProjectProblem::Unreadable)?,
            is_header: true,
        });
    }
    Ok(cut_all(text, places))
}

struct Place {
    range: Range<usize>,
    is_header: bool,
}

fn has_header(table: &Table) -> bool {
    !table.is_implicit() && !table.is_dotted()
}

fn find_table(table: &Table, places: &mut Vec<Place>) -> Result<(), ProjectProblem> {
    if has_header(table) {
        places.push(Place {
            range: table.span().ok_or(ProjectProblem::Unreadable)?,
            is_header: true,
        });
    }
    for (key, _) in table {
        find_values(table, key, places)?;
    }
    Ok(())
}

fn find_values(table: &Table, key: &str, places: &mut Vec<Place>) -> Result<(), ProjectProblem> {
    let (key, item) = table.get_key_value(key).ok_or(ProjectProblem::Unreadable)?;
    match item {
        Item::Table(inner) => find_table(inner, places),
        Item::Value(value) => {
            let (key, value) = (key.span(), value.span());
            let (key, value) = key.zip(value).ok_or(ProjectProblem::Unreadable)?;
            places.push(Place {
                range: key.start..value.end,
                is_header: false,
            });
            Ok(())
        }
        Item::None | Item::ArrayOfTables(_) => Err(ProjectProblem::Unreadable),
    }
}

fn cut_all(text: &str, mut places: Vec<Place>) -> String {
    places.sort_by_key(|place| place.range.start);
    let mut now = text.to_string();
    for Place { range, is_header } in places.into_iter().rev() {
        now = cut_lines(&now, range, is_header);
    }
    now
}

fn cut_lines(text: &str, range: Range<usize>, is_header: bool) -> String {
    let start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
    let end = text[range.end..].find('\n');
    let end = end.map_or(text.len(), |at| range.end + at + 1);
    let comment = text[range.end..end].trim_start();
    if !comment.is_empty() {
        let line = &text[start..range.start];
        let indent = line.len() - line.trim_start().len();
        return splice(text, start + indent..end - comment.len(), "");
    }
    let is_last_open = end == text.len() && !text.ends_with('\n');
    let mut now = splice(text, start..end, "");
    if is_last_open {
        now.truncate(without_eol(&now).len());
    }
    if !is_header {
        return now;
    }
    if is_last_open {
        now.truncate(without_eol(&now).len());
        return now;
    }
    let (above, below) = now.split_at(start);
    let line_above = without_eol(above);
    let is_empty_above =
        line_above.len() < above.len() && (line_above.is_empty() || line_above.ends_with('\n'));
    let line_below = below.lines().next().unwrap_or_default();
    if is_empty_above && line_below.trim().is_empty() {
        return splice(&now, line_above.len()..start, "");
    }
    now
}

fn without_eol(text: &str) -> &str {
    let text_only = text.strip_suffix('\n');
    text_only.map_or(text, |text| text.strip_suffix('\r').unwrap_or(text))
}

fn cut_member(text: &str, all: &InlineTable, id: &str) -> Result<String, ProjectProblem> {
    let mut places = Vec::new();
    for (name, _) in all {
        let (key, item) = all.get_key_value(name).ok_or(ProjectProblem::Unreadable)?;
        let place = key.span().zip(item.as_value().and_then(end_of));
        let (key, end) = place.ok_or(ProjectProblem::Unreadable)?;
        places.push((name, key.start..end));
    }
    places.sort_by_key(|(_, place)| place.start);
    let at = places.iter().position(|(name, _)| *name == id);
    let at = at.ok_or(ProjectProblem::Unreadable)?;
    let place = places[at].1.clone();
    let gone = match (at.checked_sub(1).map(|at| &places[at]), places.get(at + 1)) {
        (_, Some((_, next))) => place.start..next.start,
        (Some((_, before)), None) => before.end..place.end,
        (None, None) => place,
    };
    let between = text.get(gone.clone());
    if between.is_none_or(|between| between.contains('#')) {
        return Err(ProjectProblem::Unreadable);
    }
    Ok(splice(text, gone, ""))
}

pub fn set_table_strings(
    text: Option<&str>,
    file: &str,
    path: [&str; 2],
    set: &BTreeMap<String, String>,
    unset: &BTreeSet<String>,
) -> Result<Edited, ProjectProblem> {
    if set.is_empty() && unset.is_empty() {
        return Ok(Edited::Same);
    }
    let text = text.unwrap_or_default();
    let [outer, table] = path;
    let before: toml::Table = toml::from_str(text)
        .map_err(|_| ProjectProblem::failed(&format!("{file} could not be read as TOML")))?;
    let not_a_table = |what: &str| {
        let why = format!("{what} in {file} is not a table");
        Err(ProjectProblem::failed(&why))
    };
    let all = before.get(outer);
    if all.is_some_and(|all| !all.is_table()) {
        return not_a_table(outer);
    }
    let there = all.and_then(|all| all.get(table));
    if there.is_some_and(|there| !there.is_table()) {
        return not_a_table(&format!("{outer}.{table}"));
    }

    let is_set = |all: Option<&toml::Value>, key: &str, value: &str| {
        all.and_then(|all| all.get(key)).and_then(|v| v.as_str()) == Some(value)
    };
    let edit = || {
        let mut now = text.to_string();
        for (key, value) in set.iter().filter(|(key, value)| !is_set(there, key, value)) {
            now = set_string(&now, path, key, value)?;
        }
        for key in unset {
            now = take_string(&now, path, key, false)?;
        }
        Ok::<_, ProjectProblem>(now)
    };
    let now = edit().map_err(|_| changed_unsafely(file))?;
    if now == text {
        return Ok(Edited::Same);
    }

    let after: toml::Table = toml::from_str(&now).map_err(|_| changed_unsafely(file))?;
    let there = after.get(outer).and_then(|all| all.get(table));
    let has = |key: &String| there.is_some_and(|all| all.get(key).is_some());
    let is_right =
        set.iter().all(|(key, value)| is_set(there, key, value)) && !unset.iter().any(has);
    let rest = |mut file: toml::Table| {
        if let Some(all) = file.get_mut(outer).and_then(toml::Value::as_table_mut) {
            if let Some(strings) = all.get_mut(table).and_then(toml::Value::as_table_mut) {
                strings.retain(|key, _| !set.contains_key(key) && !unset.contains(key));
                if strings.is_empty() {
                    all.remove(table);
                }
            }
            if all.is_empty() {
                file.remove(outer);
            }
        }
        file
    };
    if !is_right || rest(after) != rest(before) {
        return Err(changed_unsafely(file));
    }
    Ok(Edited::To(now))
}

fn locate(text: &str) -> Result<Parsed<'_>, ProjectProblem> {
    Document::parse(text).map_err(|_| ProjectProblem::Unreadable)
}

fn set_string(
    text: &str,
    path: [&str; 2],
    key: &str,
    value: &str,
) -> Result<String, ProjectProblem> {
    let file = locate(text)?;
    let all = file.get(path[0]).and_then(Item::as_table_like);
    let strings = all.and_then(|all| all.get(path[1])?.as_table_like());
    let Some(there) = strings.and_then(|strings| strings.get(key)) else {
        return add_string(text, path, key, value);
    };
    let is_dotted = |value: &&Value| value.as_inline_table().is_some_and(InlineTable::is_dotted);
    match there.as_value().filter(|value| !is_dotted(value)) {
        Some(there) => {
            let place = there.span().ok_or(ProjectProblem::Unreadable)?;
            Ok(splice(text, place, &quoted(value)))
        }
        None => add_string(&take_string(text, path, key, true)?, path, key, value),
    }
}

fn add_string(
    text: &str,
    path: [&str; 2],
    key: &str,
    value: &str,
) -> Result<String, ProjectProblem> {
    let file = locate(text)?;
    let new = format!("{} = {}", key_text(key), quoted(value));
    let [outer, table] = path.map(key_text);
    if let Some(inline) = Inline::find(&file, &path) {
        let strings = inline.table.get(path[1]).and_then(Value::as_inline_table);
        let (end, new) = match (inline.lead, strings) {
            ([], _) => (last_end(inline.table), new),
            (_, Some(dotted)) => (last_end(dotted), format!("{table}.{new}")),
            (_, None) => (last_end(inline.table), format!("{table} = {{ {new} }}")),
        };
        if let Some(end) = end {
            return Ok(splice(text, end..end, &format!(", {new}")));
        }
        let place = inline.table.span().ok_or(ProjectProblem::Unreadable)?;
        let inside = place.start + 1..place.end - 1;
        return Ok(match text[inside.clone()].trim().is_empty() {
            true => splice(text, inside, &format!(" {new} ")),
            false => splice(text, inside.end..inside.end, &format!("{new} ")),
        });
    }

    let all = file.get(path[0]).and_then(Item::as_table);
    let strings = all.and_then(|all| all.get(path[1])?.as_table());
    let Some(strings) = strings.filter(|strings| !strings.is_implicit() || strings.is_dotted())
    else {
        return Ok(add_table(text, &format!("{outer}.{table}"), &new));
    };
    let keys = strings
        .iter()
        .filter(|(_, item)| end_of_lines(item).is_some());
    let keys = keys.filter_map(|(key, _)| strings.get_key_value(key)?.0.span());
    let (start, end) = match (keys.map(|key| key.start).max(), end_of_table(strings)) {
        (Some(start), Some(end)) => (start, end),
        _ => {
            let header = strings.span().ok_or(ProjectProblem::Unreadable)?;
            (header.start, header.end)
        }
    };
    let before = &text[text[..start].rfind('\n').map_or(0, |at| at + 1)..start];
    let eol = eol_of(text);
    Ok(match text[end..].find('\n') {
        Some(at) => {
            let next = end + at + 1;
            splice(text, next..next, &format!("{before}{new}{eol}"))
        }
        None => format!("{text}{eol}{before}{new}"),
    })
}

fn end_of_table(table: &Table) -> Option<usize> {
    table
        .iter()
        .filter_map(|(_, item)| end_of_lines(item))
        .max()
}

fn end_of_lines(item: &Item) -> Option<usize> {
    match item {
        Item::Value(value) => end_of(value),
        Item::Table(table) if table.is_dotted() => end_of_table(table),
        _ => None,
    }
}

fn take_string(
    text: &str,
    path: [&str; 2],
    key: &str,
    stays: bool,
) -> Result<String, ProjectProblem> {
    let file = locate(text)?;
    if let Some(inline) = Inline::find(&file, &path) {
        let lead = [inline.lead, &[key]].concat();
        let members = members(text, inline.table)?;
        let mut strings = members.iter().filter(|m| m.path.starts_with(inline.lead));
        if !members.iter().any(|m| m.path.starts_with(&lead)) {
            return Ok(text.to_string());
        }
        return match !stays && strings.all(|m| m.path.starts_with(&lead)) {
            true => take_inline(text, &file, path),
            false => cut_members(text, &members, &lead),
        };
    }

    let all = file.get(path[0]).and_then(Item::as_table);
    let strings = all.and_then(|all| all.get(path[1])?.as_table());
    let Some((strings, there)) = strings.and_then(|all| Some((all, all.get(key)?))) else {
        return Ok(text.to_string());
    };
    let mut places = Vec::new();
    match there {
        Item::ArrayOfTables(tables) => {
            for table in tables {
                find_table(table, &mut places)?;
            }
        }
        _ => find_values(strings, key, &mut places)?,
    }
    if !stays && strings.len() == 1 && has_header(strings) {
        places.push(Place {
            range: strings.span().ok_or(ProjectProblem::Unreadable)?,
            is_header: true,
        });
    }
    Ok(cut_all(text, places))
}

fn take_inline(text: &str, file: &Parsed<'_>, path: [&str; 2]) -> Result<String, ProjectProblem> {
    let all = file.get(path[0]).ok_or(ProjectProblem::Unreadable)?;
    let mut going = Vec::new();
    let strings = all.as_table_like().and_then(|all| all.get(path[1]));
    going.extend(strings.and_then(Item::as_inline_table));
    let mut places = Vec::new();
    match (all.as_inline_table(), all.as_table()) {
        (Some(all), _) => {
            let members = members(text, all)?;
            if !members.iter().all(|m| m.path[0] == path[1]) {
                check_no_comment(text, &going)?;
                return cut_members(text, &members, &path[1..]);
            }
            going.push(all);
            find_values(file.as_table(), path[0], &mut places)?;
        }
        (None, Some(all)) => find_values(all, path[1], &mut places)?,
        (None, None) => return Err(ProjectProblem::Unreadable),
    }
    check_no_comment(text, &going)?;
    Ok(cut_all(text, places))
}

fn check_no_comment(text: &str, tables: &[&InlineTable]) -> Result<(), ProjectProblem> {
    for table in tables.iter().filter(|table| !table.is_dotted()) {
        let place = table.span().ok_or(ProjectProblem::Unreadable)?;
        let mut at = place.start;
        for member in members(text, table)? {
            if text[at..member.range.start].contains('#') {
                return Err(ProjectProblem::Unreadable);
            }
            at = member.range.end;
        }
        if text[at..place.end].contains('#') {
            return Err(ProjectProblem::Unreadable);
        }
    }
    Ok(())
}

struct Inline<'a> {
    table: &'a InlineTable,
    lead: &'a [&'a str],
}

impl<'a> Inline<'a> {
    fn find(file: &'a Parsed<'_>, path: &'a [&'a str; 2]) -> Option<Inline<'a>> {
        let all = file.get(path[0])?;
        let strings = all.as_table_like().and_then(|all| all.get(path[1]));
        let strings = strings.and_then(Item::as_inline_table);
        match strings.filter(|strings| !strings.is_dotted()) {
            Some(table) => Some(Inline { table, lead: &[] }),
            None => all.as_inline_table().map(|table| Inline {
                table,
                lead: &path[1..],
            }),
        }
    }
}

struct InlineMember<'a> {
    path: Vec<&'a str>,
    range: Range<usize>,
}

fn members<'a>(
    text: &str,
    table: &'a InlineTable,
) -> Result<Vec<InlineMember<'a>>, ProjectProblem> {
    let mut all = Vec::new();
    find_members(table, &[], &mut all)?;
    all.sort_by_key(|member| member.range.start);
    let mut at = table.span().ok_or(ProjectProblem::Unreadable)?.start + 1;
    for (n, member) in all.iter_mut().enumerate() {
        if member.path.len() > 1 {
            // toml_edit's place of a member starts with the last part of its key.
            let mut gap = &text[at..member.range.start];
            if n > 0 {
                gap = gap.split_once(',').ok_or(ProjectProblem::Unreadable)?.1;
            }
            let line = gap.rsplit_once('\n').map_or(gap, |(_, line)| line);
            let line = line.trim_start();
            let key = line.strip_prefix(',').unwrap_or(line);
            member.range.start -= key.trim_start().len();
        }
        at = member.range.end;
    }
    Ok(all)
}

fn find_members<'a>(
    table: &'a InlineTable,
    lead: &[&'a str],
    all: &mut Vec<InlineMember<'a>>,
) -> Result<(), ProjectProblem> {
    for (name, value) in table {
        let path = [lead, &[name]].concat();
        if let Some(dotted) = value.as_inline_table().filter(|table| table.is_dotted()) {
            find_members(dotted, &path, all)?;
            continue;
        }
        let key = table.get_key_value(name).and_then(|(key, _)| key.span());
        let place = key.zip(value.span()).ok_or(ProjectProblem::Unreadable)?;
        all.push(InlineMember {
            path,
            range: place.0.start..place.1.end,
        });
    }
    Ok(())
}

fn cut_members(
    text: &str,
    members: &[InlineMember<'_>],
    lead: &[&str],
) -> Result<String, ProjectProblem> {
    let mut now = text.to_string();
    let mut end = members.len();
    while let Some(last) = members[..end]
        .iter()
        .rposition(|m| m.path.starts_with(lead))
    {
        let stays = members[..last]
            .iter()
            .rposition(|m| !m.path.starts_with(lead));
        let first = stays.map_or(0, |at| at + 1);
        let run = &members[first..=last];
        let (from, to) = match (stays, members.get(last + 1)) {
            (_, Some(next)) => (run[0].range.start, next.range.start),
            (Some(before), None) => (members[before].range.end, run[run.len() - 1].range.end),
            (None, None) => (run[0].range.start, run[run.len() - 1].range.end),
        };
        let mut at = from;
        let ranges = run.iter().map(|m| m.range.clone());
        for range in ranges.chain(once(to..to)) {
            if text[at..range.start].contains('#') {
                return Err(ProjectProblem::Unreadable);
            }
            at = range.end;
        }
        now = splice(&now, from..to, "");
        end = first;
    }
    Ok(now)
}

fn key_text(key: &str) -> String {
    let is_plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-');
    match !key.is_empty() && key.bytes().all(is_plain) {
        true => key.to_string(),
        false => quoted(key),
    }
}

/// JSON's way to write a string leaves U+007F as it is, which TOML does not take.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out += "\\\"",
            '\\' => out += "\\\\",
            '\n' => out += "\\n",
            '\r' => out += "\\r",
            '\t' => out += "\\t",
            c if c.is_ascii_control() => out += &format!("\\u{:04X}", u32::from(c)),
            c => out.push(c),
        }
    }
    out + "\""
}
