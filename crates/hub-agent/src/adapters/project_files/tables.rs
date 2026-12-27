//! Changing a single plugin in the text of a TOML file with `[plugins."<id>"]` tables. The parser
//! only says where things are: the text is changed in place, so what belongs to the user, comments
//! and line ends too, stays as it is written.

use std::collections::BTreeMap;
use std::ops::Range;

use toml_edit::{Document, InlineTable, Item, Table, TableLike, Value};

use super::{Edited, eol_of, splice};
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

/// Leaves, of the plugins whose id ends in `ending`, those in `wanted`, on or off as it says.
pub(crate) fn set_tables(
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
        // Nothing can be added to one of these from outside.
        let place = all.span().ok_or(ProjectProblem::Unreadable)?;
        let new = format!("{key} = {{ {ENABLED} = {on} }}");
        return Ok(match last_end(all) {
            Some(end) => splice(text, end..end, &format!(", {new}")),
            None => splice(text, place, &format!("{{ {new} }}")),
        });
    }
    let eol = eol_of(text);
    let mut now = text.to_string();
    let ends_line = text.is_empty() || text.ends_with('\n');
    if !ends_line {
        now += eol;
    }
    if !text.is_empty() {
        now += eol;
    }
    now += &format!("[{PLUGINS}.{key}]{eol}{ENABLED} = {on}");
    if ends_line {
        now += eol;
    }
    Ok(now)
}

/// Where the last value in the table ends.
fn last_end(table: &InlineTable) -> Option<usize> {
    table.iter().filter_map(|(_, value)| end_of(value)).max()
}

fn end_of(value: &Value) -> Option<usize> {
    // The place of a table made by a dotted key is only the key.
    match value.as_inline_table().filter(|table| table.is_dotted()) {
        Some(table) => last_end(table),
        None => value.span().map(|place| place.end),
    }
}

/// Takes the plugin out, and what holds it when nothing else is in that.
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
    let is_written = !all.is_implicit() && !all.is_dotted();
    if all.len() == 1 && is_written {
        places.push(Place {
            range: all.span().ok_or(ProjectProblem::Unreadable)?,
            is_header: true,
        });
    }
    Ok(cut_all(text, places))
}

/// A header, or a key with its value.
struct Place {
    range: Range<usize>,
    is_header: bool,
}

/// Adds where everything is that says something about `key` of `table`.
fn find_values(table: &Table, key: &str, places: &mut Vec<Place>) -> Result<(), ProjectProblem> {
    let (key, item) = table.get_key_value(key).ok_or(ProjectProblem::Unreadable)?;
    match item {
        Item::Table(inner) => {
            if !inner.is_implicit() && !inner.is_dotted() {
                places.push(Place {
                    range: inner.span().ok_or(ProjectProblem::Unreadable)?,
                    is_header: true,
                });
            }
            for (key, _) in inner {
                find_values(inner, key, places)?;
            }
            Ok(())
        }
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
    // From the end, so that the places before stay right.
    for Place { range, is_header } in places.into_iter().rev() {
        now = cut_lines(&now, range, is_header);
    }
    now
}

/// Takes out what is at `range`, which nothing but a comment shares its lines with. The comment
/// stays, and with a header goes the empty line that [`add`] put before it.
fn cut_lines(text: &str, range: Range<usize>, is_header: bool) -> String {
    let start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
    let end = text[range.end..].find('\n');
    let end = end.map_or(text.len(), |at| range.end + at + 1);
    let comment = text[range.end..end].trim_start();
    if !comment.is_empty() {
        // The rest of a dotted key is before `range`.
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

/// `text` without the line end it ends with.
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
    // Up to the next one, or from the one before. What cannot be cut like that, as with a comment
    // or a dotted key in between, is found out when the result is read.
    let gone = match (at.checked_sub(1).map(|at| &places[at]), places.get(at + 1)) {
        (_, Some((_, next))) => place.start..next.start,
        (Some((_, before)), None) => before.end..place.end,
        (None, None) => place,
    };
    let between = &text[gone.clone()];
    if between.contains('#') {
        return Err(ProjectProblem::Unreadable);
    }
    Ok(splice(text, gone, ""))
}
