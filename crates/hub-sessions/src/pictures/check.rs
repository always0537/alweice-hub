use std::cell::RefCell;

use lol_html::{HtmlRewriter, Settings, element, text};

const PICTURE_LIB: &str = "/picture-lib/";

const HTTPS: &str = "https://";

#[derive(Debug, PartialEq)]
pub(crate) enum Refused {
    Address(String),
    Embedded(String),
}

/// In strict mode lol_html gives up on the rare markup whose parsing depends on the tree around
/// it. The non-strict mode guesses, so what comes after that markup is checked too.
pub(crate) fn first_external(html: &str) -> Option<Refused> {
    let (found, finished) = scan(html, true);
    if found.is_some() || finished {
        return found;
    }
    scan(html, false).0
}

pub(super) fn scan(html: &str, strict: bool) -> (Option<Refused>, bool) {
    let found: RefCell<Option<Refused>> = RefCell::new(None);
    let style = RefCell::new(String::new());
    let note = |value: Option<Refused>| {
        let mut found = found.borrow_mut();
        if found.is_none() {
            *found = value;
        }
    };
    let settings = Settings::new()
        .with_strict(strict)
        .append_element_content_handler(element!("*", |el| {
            let tag = el.tag_name();
            for attr in el.attributes() {
                let name = attr.name();
                let value = decode_entities(&attr.value());
                let checked = match name.to_ascii_lowercase().as_str() {
                    "src" if tag.eq_ignore_ascii_case("embed") => embedded_url(&value),
                    "data" if tag.eq_ignore_ascii_case("object") => embedded_url(&value),
                    "src" | "poster" => external_url(&value),
                    "srcset" => srcset_urls(&value).find_map(|u| external_url(&u)),
                    "style" => first_external_css(&value),
                    "href" if tag.eq_ignore_ascii_case("link") || is_svg_ref(&tag) => {
                        external_url(&value)
                    }
                    "xlink:href" if is_svg_ref(&tag) => external_url(&value),
                    _ => None,
                };
                if checked.is_some() {
                    note(checked);
                    break;
                }
            }
            Ok(())
        }))
        .append_element_content_handler(text!("style", |chunk| {
            // A style's text may come in several chunks; check it once it is whole.
            let mut text = style.borrow_mut();
            text.push_str(chunk.as_str());
            if chunk.last_in_text_node() {
                note(first_external_css(&text));
                text.clear();
            }
            Ok(())
        }));
    let mut rewriter = HtmlRewriter::new(settings, |_: &[u8]| {});
    let finished = rewriter.write(html.as_bytes()).is_ok() && rewriter.end().is_ok();
    let found = found.borrow_mut().take();
    (found, finished)
}

fn is_svg_ref(tag: &str) -> bool {
    ["image", "use", "feimage"]
        .iter()
        .any(|t| tag.eq_ignore_ascii_case(t))
}

fn external_url(value: &str) -> Option<Refused> {
    let value = clean(value);
    let allowed = starts_with_ignore_case(&value, HTTPS) || is_inline_or_built_in(&value);
    (!allowed).then_some(Refused::Address(value))
}

fn embedded_url(value: &str) -> Option<Refused> {
    let value = clean(value);
    (!is_inline_or_built_in(&value)).then_some(Refused::Embedded(value))
}

fn is_inline_or_built_in(url: &str) -> bool {
    starts_with_ignore_case(url, "data:")
        || starts_with_ignore_case(url, "blob:")
        || url.starts_with('#')
        || url.starts_with(PICTURE_LIB)
}

fn starts_with_ignore_case(url: &str, prefix: &str) -> bool {
    url.get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// Browsers drop the ASCII whitespace and control characters around a URL and every tab, CR and
/// LF in it.
fn clean(value: &str) -> String {
    let trimmed = value.trim_matches(|c: char| c <= ' ');
    let mut out: String = trimmed
        .chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
        .collect();
    for quote in ['"', '\''] {
        if out.len() >= 2 && out.starts_with(quote) && out.ends_with(quote) {
            out = out[1..out.len() - 1].to_string();
            break;
        }
    }
    out
}

/// As in HTML, a URL runs to the next whitespace: a comma inside a `data:` URL does not split it.
fn srcset_urls(value: &str) -> impl Iterator<Item = String> + '_ {
    let mut rest = value;
    std::iter::from_fn(move || {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        if rest.is_empty() {
            return None;
        }
        let end = rest
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(rest.len());
        let url = rest[..end].trim_end_matches(',').to_string();
        let ended_with_comma = rest[..end].ends_with(',');
        rest = &rest[end..];
        if !ended_with_comma {
            rest = rest.find(',').map_or("", |i| &rest[i..]);
        }
        Some(url)
    })
}

fn first_external_css(css: &str) -> Option<Refused> {
    let css = decode_css_escapes(css);
    let lower = css.to_ascii_lowercase();
    let mut i = 0;
    while i < css.len() {
        let rest = &lower[i..];
        if rest.starts_with("url(") {
            let start = i + 4;
            let inner = &css[start..];
            let trimmed = inner.trim_start();
            let (value, end) = match trimmed.chars().next() {
                // A quoted URL ends at its closing quote: a `)` inside it is part of it.
                Some(quote @ ('"' | '\'')) => {
                    let from = start + (inner.len() - trimmed.len()) + 1;
                    let close = css[from..].find(quote).map_or(css.len(), |e| from + e);
                    (&css[from..close], close)
                }
                _ => {
                    let close = inner.find(')').map_or(css.len(), |e| start + e);
                    (&css[start..close], close)
                }
            };
            if let Some(v) = external_url(value) {
                return Some(v);
            }
            i = end;
        } else if rest.starts_with("@import") {
            let after = skip_css_space(&css, i + "@import".len());
            if let Some(quote @ ('"' | '\'')) = css[after..].chars().next() {
                let start = after + 1;
                let end = css[start..].find(quote).map_or(css.len(), |e| start + e);
                if let Some(v) = external_url(&css[start..end]) {
                    return Some(v);
                }
                i = end;
            } else {
                i = after;
            }
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    None
}

fn skip_css_space(css: &str, mut i: usize) -> usize {
    loop {
        let rest = &css[i..];
        let trimmed = rest.trim_start();
        i += rest.len() - trimmed.len();
        if let Some(comment) = trimmed.strip_prefix("/*") {
            i += 2 + comment.find("*/").map_or(comment.len(), |e| e + 2);
        } else {
            return i;
        }
    }
}

/// In CSS, `\` and 1 to 6 hexadecimal digits (and one optional whitespace after them) is that
/// character; `\` and any other character is that character.
fn decode_css_escapes(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut chars = css.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let mut hex = String::new();
        while hex.len() < 6 {
            match chars.peek() {
                Some(h) if h.is_ascii_hexdigit() => {
                    hex.push(*h);
                    chars.next();
                }
                _ => break,
            }
        }
        if hex.is_empty() {
            if let Some(next) = chars.next() {
                out.push(next);
            }
            continue;
        }
        if chars.peek().is_some_and(|w| w.is_ascii_whitespace()) {
            chars.next();
        }
        out.push(code_point(u32::from_str_radix(&hex, 16).unwrap_or(0)));
    }
    out
}

/// lol_html leaves character references in attribute values. A named one not decoded here stays,
/// and a value starting with one is refused.
fn decode_entities(value: &str) -> String {
    const NAMED: [(&str, char); 5] = [
        ("amp;", '&'),
        ("lt;", '<'),
        ("gt;", '>'),
        ("quot;", '"'),
        ("apos;", '\''),
    ];
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(num) = rest.strip_prefix('#') {
            let (radix, digits_from) = match num.chars().next() {
                Some('x' | 'X') => (16, 1),
                _ => (10, 0),
            };
            let digits = &num[digits_from..];
            let len = digits
                .find(|c: char| !c.is_digit(radix))
                .unwrap_or(digits.len());
            if len > 0 {
                let n = u32::from_str_radix(&digits[..len], radix).unwrap_or(u32::MAX);
                out.push(code_point(n));
                let after = &digits[len..];
                rest = after.strip_prefix(';').unwrap_or(after);
                continue;
            }
        }
        if let Some((name, c)) = NAMED.iter().find(|(name, _)| rest.starts_with(name)) {
            out.push(*c);
            rest = &rest[name.len()..];
            continue;
        }
        out.push('&');
    }
    out.push_str(rest);
    out
}

/// U+FFFD when `n` is no character, as browsers do.
fn code_point(n: u32) -> char {
    match n {
        0 => char::REPLACEMENT_CHARACTER,
        n => char::from_u32(n).unwrap_or(char::REPLACEMENT_CHARACTER),
    }
}

pub(crate) fn has_viewport(html: &str) -> bool {
    let found = std::cell::Cell::new(false);
    let settings = Settings::new().append_element_content_handler(element!("meta", |el| {
        if el
            .get_attribute("name")
            .is_some_and(|n| decode_entities(&n).trim().eq_ignore_ascii_case("viewport"))
        {
            found.set(true);
        }
        Ok(())
    }));
    let mut rewriter = HtmlRewriter::new(settings, |_: &[u8]| {});
    if rewriter.write(html.as_bytes()).is_ok() {
        let _ = rewriter.end();
    }
    found.get()
}
