//! Check 6 of `render_html`: whether a picture would load anything from outside (PRD-24
//! decision 1). The picture page's CSP blocks such loads anyway; this check refuses the file up
//! front so the agent learns why and can fix it.
//!
//! What is looked at: `src`, every candidate of `srcset` and `poster` on any element, `data` of
//! `<object>`, `href` of `<link>`, `href` and `xlink:href` of SVG `<image>`, `<use>` and
//! `<feImage>`, and every `url(...)` and `@import` in `<style>` and in `style` attributes. A
//! value may only be a `data:` or `blob:` URL, a `#fragment`, or a path under `/picture-lib/`.
//! `<a href>` is not looked at: links do not load anything (and do not open in a picture).

use std::cell::RefCell;

use lol_html::{HtmlRewriter, Settings, element, text};

/// The paths of the built-in libraries start with this.
const PICTURE_LIB: &str = "/picture-lib/";

/// The first value in `html` that would load something from outside, cleaned (see [`clean`]),
/// or `None`.
///
/// lol_html parses like a browser and does not fail on broken HTML. In its strict mode it gives
/// up on the rare markup whose parsing depends on the tree around it; the file is then read
/// again in its non-strict mode, which guesses, so that what comes after that markup is
/// checked too.
pub(crate) fn first_external(html: &str) -> Option<String> {
    let (found, finished) = scan(html, true);
    if found.is_some() || finished {
        return found;
    }
    scan(html, false).0
}

/// One pass over `html`: the first external value, and whether the parser got to the end.
pub(super) fn scan(html: &str, strict: bool) -> (Option<String>, bool) {
    let found: RefCell<Option<String>> = RefCell::new(None);
    let style = RefCell::new(String::new());
    let note = |value: Option<String>| {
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
                    "src" | "poster" => external_url(&value),
                    "srcset" => srcset_urls(&value).find_map(|u| external_url(&u)),
                    "style" => first_external_css(&value),
                    "data" if tag.eq_ignore_ascii_case("object") => external_url(&value),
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

/// The SVG elements whose `href` loads something.
fn is_svg_ref(tag: &str) -> bool {
    ["image", "use", "feimage"]
        .iter()
        .any(|t| tag.eq_ignore_ascii_case(t))
}

/// The cleaned `value` when it is not allowed; `None` when it is.
fn external_url(value: &str) -> Option<String> {
    let value = clean(value);
    let lower = value.to_ascii_lowercase();
    let allowed = lower.starts_with("data:")
        || lower.starts_with("blob:")
        || value.starts_with('#')
        || value.starts_with(PICTURE_LIB);
    (!allowed).then_some(value)
}

/// What a browser makes of a URL: the ASCII whitespace and control characters around it are
/// dropped and every tab, CR and LF in it removed; then a pair of quotes around it goes.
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

/// The URLs of a `srcset`, split the way HTML does: a URL is a run of non-whitespace (without
/// the commas at its end), and what follows it up to the next comma describes it. So a comma
/// inside a `data:` URL does not split it.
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
            // Skip the descriptors.
            rest = rest.find(',').map_or("", |i| &rest[i..]);
        }
        Some(url)
    })
}

/// The first `url(...)` or `@import` value in a style sheet (or a `style` attribute) that is
/// not allowed, after CSS escapes are undone.
fn first_external_css(css: &str) -> Option<String> {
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
                // A quoted URL ends at its closing quote: a `)` inside it (`rgb(...)` in an
                // SVG data URL) is part of it.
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
            // `@import url(...)` is found as a url( on the next round.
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

/// The index after the whitespace and comments at `i`.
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

/// Undoes CSS escapes: `\` and 1 to 6 hexadecimal digits (and one optional whitespace after
/// them) is that character; `\` and any other character is that character.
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

/// Decodes the HTML character references lol_html leaves in attribute values: numeric ones
/// (`&#104;`, `&#x68;`) and `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`. Other named ones stay
/// as they are; a value starting with one is not allowed, so it is refused rather than let
/// through.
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

/// The character `n`, or U+FFFD when it is none (as browsers do).
fn code_point(n: u32) -> char {
    match n {
        0 => char::REPLACEMENT_CHARACTER,
        n => char::from_u32(n).unwrap_or(char::REPLACEMENT_CHARACTER),
    }
}

/// Whether `html` has a `<meta name="viewport">` of its own (the name in any case).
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
