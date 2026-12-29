//! Changing a single setting in the text of a JSON file. Everything else stays as it is written:
//! parsing the file and writing it again would sort its keys and lay it out anew.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use serde_json::Value;

use super::{Edited, changed_unsafely, eol_of, splice};
use crate::plugins::ProjectProblem;

/// Where a value is in the text.
struct Node {
    range: Range<usize>,
    items: Items,
}

enum Items {
    Object(Vec<Member>),
    Array(Vec<Node>),
    Other,
}

struct Member {
    key: String,
    start: usize,
    value: Node,
}

impl Node {
    /// Where each member or element is.
    fn ranges(&self) -> Vec<Range<usize>> {
        match &self.items {
            Items::Object(members) => {
                let ranges = members.iter().map(|m| m.start..m.value.range.end);
                ranges.collect()
            }
            Items::Array(elements) => elements.iter().map(|e| e.range.clone()).collect(),
            Items::Other => Vec::new(),
        }
    }

    fn members(&self) -> &[Member] {
        match &self.items {
            Items::Object(members) => members,
            _ => &[],
        }
    }

    fn member(&self, key: &str) -> Option<&Member> {
        self.members().iter().find(|member| member.key == key)
    }
}

/// Finds the places in a text that is known to be JSON. `None` when a key is there twice.
struct Scanner<'a> {
    text: &'a str,
    at: usize,
}

impl Scanner<'_> {
    fn peek(&mut self) -> Option<u8> {
        let rest = &self.text.as_bytes()[self.at..];
        self.at += rest.iter().take_while(|b| b.is_ascii_whitespace()).count();
        self.text.as_bytes().get(self.at).copied()
    }

    /// Moves past `byte` when it is next.
    fn eat(&mut self, byte: u8) -> bool {
        let is_next = self.peek() == Some(byte);
        self.at += usize::from(is_next);
        is_next
    }

    fn string(&mut self) -> Option<Range<usize>> {
        let start = self.at;
        let mut is_escaped = true;
        for (at, byte) in self.text.bytes().enumerate().skip(start) {
            match byte {
                _ if is_escaped => is_escaped = false,
                b'\\' => is_escaped = true,
                b'"' => {
                    self.at = at + 1;
                    return Some(start..self.at);
                }
                _ => {}
            }
        }
        None
    }

    fn node(&mut self) -> Option<Node> {
        let first = self.peek()?;
        let start = self.at;
        let items = match first {
            b'{' => {
                self.at += 1;
                Items::Object(self.object()?)
            }
            b'[' => {
                self.at += 1;
                let mut elements = Vec::new();
                while !self.eat(b']') {
                    elements.push(self.node()?);
                    self.eat(b',');
                }
                Items::Array(elements)
            }
            b'"' => {
                self.string()?;
                Items::Other
            }
            _ => {
                let rest = self.text[start..].bytes();
                let is_part = |b: &u8| !b.is_ascii_whitespace() && !matches!(b, b',' | b']' | b'}');
                self.at += rest.take_while(is_part).count();
                Items::Other
            }
        };
        Some(Node {
            range: start..self.at,
            items,
        })
    }

    fn object(&mut self) -> Option<Vec<Member>> {
        let mut members = Vec::new();
        let mut keys = BTreeSet::new();
        while !self.eat(b'}') {
            self.peek()?;
            let key = self.string()?;
            let start = key.start;
            let key: String = serde_json::from_str(&self.text[key]).ok()?;
            if !keys.insert(key.clone()) || !self.eat(b':') {
                return None;
            }
            let value = self.node()?;
            members.push(Member { key, start, value });
            self.eat(b',');
        }
        Some(members)
    }
}

/// Why a text cannot be changed.
enum Unfit {
    NotAnObject,
    SameKeyTwice,
}

/// The value and the places of what `text` holds, which has to be an object.
fn read(text: &str) -> Result<(Value, Node), Unfit> {
    let value: Value = serde_json::from_str(text).map_err(|_| Unfit::NotAnObject)?;
    if !value.is_object() {
        return Err(Unfit::NotAnObject);
    }
    let node = Scanner { text, at: 0 }.node();
    Ok((value, node.ok_or(Unfit::SameKeyTwice)?))
}

/// [`read`] for what does not say why.
fn parse(text: &str) -> Result<(Value, Node), ProjectProblem> {
    read(text).map_err(|_| ProjectProblem::Unreadable)
}

/// Leaves in the object `field` of the file's object, of the members whose key ends in `ending`,
/// those in `wanted`.
pub fn set_members(
    text: Option<&str>,
    field: &str,
    ending: &str,
    wanted: &BTreeMap<String, bool>,
) -> Result<Edited, ProjectProblem> {
    let Some(text) = text else {
        let members = wanted
            .iter()
            .map(|(key, on)| (key.clone(), Value::Bool(*on)));
        return Ok(new_file(
            field,
            Value::Object(members.collect()),
            wanted.is_empty(),
        ));
    };
    let (before, _) = parse(text)?;
    if before.get(field).is_some_and(|there| !there.is_object()) {
        return Err(ProjectProblem::Unreadable);
    }
    let mut now = text.to_string();
    for (key, on) in wanted {
        now = set_member(&now, field, key, &on.to_string())?;
    }
    let mut has_removed = false;
    let extra = before.get(field).and_then(Value::as_object);
    let extra = extra.into_iter().flat_map(|members| members.keys());
    for key in extra.filter(|key| key.ends_with(ending) && !wanted.contains_key(*key)) {
        now = remove_member(&now, field, key)?;
        has_removed = true;
    }

    let without = |mut file: Value| {
        if let Some(members) = file.get_mut(field).and_then(Value::as_object_mut) {
            members.retain(|key, _| !key.ends_with(ending));
        }
        file
    };
    finish(text, now, field, has_removed, without)
}

/// Sets the strings `set` in the object `field` of the file's object, and takes the members `unset`
/// out of it. What goes wrong is said with `file`, the name of the file, and with nothing that is
/// in it. Never [`Edited::Gone`].
pub fn set_strings(
    text: Option<&str>,
    file: &str,
    field: &str,
    set: &BTreeMap<String, String>,
    unset: &BTreeSet<String>,
) -> Result<Edited, ProjectProblem> {
    if set.is_empty() && unset.is_empty() {
        return Ok(Edited::Same);
    }
    let Some(text) = text else {
        let members = set.iter();
        let members = members.map(|(key, value)| (key.clone(), Value::from(value.as_str())));
        return Ok(new_file(
            field,
            Value::Object(members.collect()),
            set.is_empty(),
        ));
    };
    let (before, _) = read(text).map_err(|unfit| {
        ProjectProblem::failed(&match unfit {
            Unfit::NotAnObject => format!("{file} could not be read as JSON"),
            Unfit::SameKeyTwice => format!("{file} has the same key twice"),
        })
    })?;
    let there = before.get(field);
    if there.is_some_and(|there| !there.is_object()) {
        let why = format!("{field} in {file} is not an object");
        return Err(ProjectProblem::failed(&why));
    }

    let is_set = |all: Option<&Value>, key: &str, value: &str| {
        all.and_then(|all| all.get(key)).and_then(Value::as_str) == Some(value)
    };
    let edit = || {
        let mut now = text.to_string();
        // The text of one that is right already may still differ: it can be escaped otherwise.
        for (key, value) in set.iter().filter(|(key, value)| !is_set(there, key, value)) {
            now = set_member(&now, field, key, &Value::from(value.as_str()).to_string())?;
        }
        // After that, so that the object does not go only to come back somewhere else.
        for key in unset {
            now = remove_member(&now, field, key)?;
        }
        Ok::<_, ProjectProblem>(now)
    };
    let now = edit().map_err(|_| changed_unsafely(file))?;
    if now == text {
        return Ok(Edited::Same);
    }

    let (after, _) = parse(&now).map_err(|_| changed_unsafely(file))?;
    let there = after.get(field);
    let has = |key: &String| there.is_some_and(|all| all.get(key).is_some());
    let is_right =
        set.iter().all(|(key, value)| is_set(there, key, value)) && !unset.iter().any(has);
    let rest = |mut file: Value| {
        let members = file.get_mut(field).and_then(Value::as_object_mut);
        let is_empty = members.is_some_and(|members| {
            members.retain(|key, _| !set.contains_key(key) && !unset.contains(key));
            members.is_empty()
        });
        if let Some(file) = file.as_object_mut().filter(|_| is_empty) {
            file.remove(field);
        }
        file
    };
    if !is_right || rest(after) != rest(before) {
        return Err(changed_unsafely(file));
    }
    Ok(Edited::To(now))
}

/// Adds the strings `add` to the array `field` of the file's object, and takes each of `take` out
/// of it once.
pub fn change_names(
    text: Option<&str>,
    field: &str,
    add: &[String],
    take: &[String],
) -> Result<Edited, ProjectProblem> {
    let Some(text) = text else {
        return Ok(new_file(field, Value::from(add.to_vec()), add.is_empty()));
    };
    names(Some(text), field)?;
    let mut now = text.to_string();
    for name in add {
        let item = Value::from(name.as_str()).to_string();
        now = add_item(&now, field, &item)?;
    }
    for name in take {
        now = remove(&now, field, |node| match &node.items {
            Items::Array(elements) => elements.iter().rposition(|element| {
                serde_json::from_str::<String>(&now[element.range.clone()])
                    .ok()
                    .as_ref()
                    == Some(name)
            }),
            _ => None,
        })?;
    }

    let without = |mut file: Value| {
        if let Some(names) = file.get_mut(field).and_then(Value::as_array_mut) {
            names.retain(|there| {
                let is_it = |name: &String| there.as_str() == Some(name);
                !add.iter().any(is_it) && !take.iter().any(is_it)
            });
        }
        file
    };
    finish(text, now, field, !take.is_empty(), without)
}

/// The strings in the array `field` of the file's object; none when it is not there.
pub fn names(text: Option<&str>, field: &str) -> Result<Vec<String>, ProjectProblem> {
    let Some(text) = text else {
        return Ok(Vec::new());
    };
    let (file, _) = parse(text)?;
    match file.get(field) {
        None => Ok(Vec::new()),
        Some(there) => {
            serde_json::from_value(there.clone()).map_err(|_| ProjectProblem::Unreadable)
        }
    }
}

/// What the member `key` of the object `field` of the file's object says; `None` when that is not
/// there, or is neither true nor false.
pub fn member_flag(text: &str, field: &str, key: &str) -> Result<Option<bool>, ProjectProblem> {
    let (file, _) = parse(text)?;
    let member = file.get(field).and_then(|field| field.get(key));
    Ok(member.and_then(Value::as_bool))
}

fn new_file(field: &str, value: Value, is_empty: bool) -> Edited {
    match is_empty {
        true => Edited::Same,
        false => Edited::To(format!("{:#}\n", serde_json::json!({ field: value }))),
    }
}

/// What came of changing `before` into `now`. `without` takes out of a file what may differ.
fn finish(
    before: &str,
    now: String,
    field: &str,
    has_removed: bool,
    without: impl Fn(Value) -> Value,
) -> Result<Edited, ProjectProblem> {
    if now == before {
        return Ok(Edited::Same);
    }
    // One that is empty goes, or comes with its first setting.
    let rest = |text: &str| {
        let (file, _) = parse(text)?;
        let mut file = without(file);
        let is_empty = match file.get(field) {
            Some(Value::Object(members)) => members.is_empty(),
            Some(Value::Array(elements)) => elements.is_empty(),
            _ => false,
        };
        if let Some(file) = file.as_object_mut().filter(|_| is_empty) {
            file.remove(field);
        }
        Ok(file)
    };
    let left = rest(&now)?;
    if left != rest(before)? {
        return Err(ProjectProblem::Unreadable);
    }
    let (_, node) = parse(&now)?;
    if has_removed && node.members().is_empty() {
        return Ok(Edited::Gone);
    }
    Ok(Edited::To(now))
}

fn set_member(text: &str, field: &str, key: &str, value: &str) -> Result<String, ProjectProblem> {
    let (_, file) = parse(text)?;
    let there = file.member(field).and_then(|field| field.value.member(key));
    if let Some(there) = there {
        return Ok(splice(text, there.value.range.clone(), value));
    }
    let item = format!("{}: {value}", Value::from(key));
    add_item(text, field, &item)
}

/// Adds `item` at the end of the object or array `field`, which is made when it is not there.
fn add_item(text: &str, field: &str, item: &str) -> Result<String, ProjectProblem> {
    let (_, file) = parse(text)?;
    if let Some(field) = file.member(field) {
        return Ok(add_to(text, &file, &field.value, |_| item.to_string()));
    }
    // A member has a key and a colon, an element is a string alone.
    let (open, close) = match serde_json::from_str::<String>(item) {
        Ok(_) => ('[', ']'),
        Err(_) => ('{', '}'),
    };
    let unit = unit_of(text, &file);
    let field = Value::from(field);
    Ok(add_to(text, &file, &file, |lines| match lines {
        Some((eol, indent)) => {
            format!("{field}: {open}{eol}{indent}{unit}{item}{eol}{indent}{close}")
        }
        None => format!("{field}: {open}{item}{close}"),
    }))
}

/// Adds an item at the end of `to`, laid out as the others there. `item` is told the line end and
/// the indentation it gets; `None` when it is on a line with something else.
fn add_to(
    text: &str,
    file: &Node,
    to: &Node,
    item: impl Fn(Option<(&str, &str)>) -> String,
) -> String {
    let ranges = to.ranges();
    let eol = eol_of(text);
    if let Some(last) = ranges.last() {
        // What is between the last one and the comma or bracket before it.
        let before = &text[to.range.start..last.start];
        let gap = &before[before.trim_end().len()..];
        let indent = gap.rsplit_once('\n').map(|(_, indent)| (eol, indent));
        let is_tight = gap.is_empty() && (ranges.len() > 1 || !text.contains(": "));
        let gap = if gap.is_empty() && !is_tight {
            " "
        } else {
            gap
        };
        return splice(text, last.end..last.end, &format!(",{gap}{}", item(indent)));
    }
    let line = &text[..to.range.start];
    let line = &line[line.rfind('\n').map_or(0, |at| at + 1)..];
    let base = &line[..line.len() - line.trim_start().len()];
    let inside = to.range.start + 1..to.range.end - 1;
    let is_one_line = !text.trim_end().contains('\n') && !file.ranges().is_empty();
    if is_one_line {
        return splice(text, inside, &item(None));
    }
    let indent = format!("{base}{}", unit_of(text, file));
    let new = item(Some((eol, &indent)));
    splice(text, inside, &format!("{eol}{indent}{new}{eol}{base}"))
}

/// What one level of the file is indented by.
fn unit_of<'a>(text: &'a str, file: &Node) -> &'a str {
    let first = file.ranges().first().map(|first| first.start);
    let gap = first.map(|start| &text[file.range.start + 1..start]);
    let indent = gap.and_then(|gap| gap.rsplit_once('\n'));
    indent.map_or("  ", |(_, indent)| indent)
}

/// Takes out the item of `field` that `find` tells the place of, and `field` too when nothing is
/// left in it.
fn remove(
    text: &str,
    field: &str,
    find: impl FnOnce(&Node) -> Option<usize>,
) -> Result<String, ProjectProblem> {
    let (_, file) = parse(text)?;
    let mut fields = file.members().iter();
    let Some(at) = fields.position(|member| member.key == field) else {
        return Ok(text.to_string());
    };
    let from = &file.members()[at].value;
    let Some(item) = find(from) else {
        return Ok(text.to_string());
    };
    Ok(match from.ranges().len() {
        1 => cut(text, &file, at),
        _ => cut(text, from, item),
    })
}

/// [`remove`] for the member `key` of the object `field`.
fn remove_member(text: &str, field: &str, key: &str) -> Result<String, ProjectProblem> {
    remove(text, field, |node| {
        let mut members = node.members().iter();
        members.position(|member| member.key == key)
    })
}

/// Takes the item `at` out of `node`, with the comma that is too many then.
fn cut(text: &str, node: &Node, at: usize) -> String {
    let ranges = node.ranges();
    let (open, close) = (node.range.start, node.range.end - 1);
    let comma_after = |item: usize| {
        let end = ranges[item].end;
        end + text[end..].find(',').unwrap_or_default()
    };
    let is_last = at + 1 == ranges.len();
    let gone = match at {
        0 if is_last => open + 1..close,
        // The gap before the next one is that one's.
        0 => open + 1..comma_after(0) + 1,
        _ if is_last => comma_after(at - 1)..ranges[at].end,
        _ => comma_after(at - 1) + 1..comma_after(at) + 1,
    };
    splice(text, gone, "")
}
