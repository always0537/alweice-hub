use axum::http::StatusCode;
use hub_base::error::ApiError;

use super::Os;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameError {
    Empty,
    Invalid(Vec<char>),
    Reserved,
    /// A dot or a space at the end, which Windows drops.
    Trailing,
}

impl NameError {
    pub(crate) fn into_api(self, name: &str) -> ApiError {
        match self {
            NameError::Empty => {
                ApiError::new(StatusCode::BAD_REQUEST, "NAME_EMPTY", "Enter a name.")
            }
            NameError::Invalid(chars) if chars.is_empty() => ApiError::new(
                StatusCode::BAD_REQUEST,
                "NAME_INVALID",
                "Names can't be . or ..",
            ),
            NameError::Invalid(chars) => {
                let shown: Vec<String> = chars.iter().map(|&c| shown_char(c)).collect();
                ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "NAME_INVALID",
                    format!("Names can't contain {}.", shown.join(" ")),
                )
            }
            NameError::Reserved => ApiError::new(
                StatusCode::BAD_REQUEST,
                "NAME_RESERVED",
                format!("{name} is reserved by Windows."),
            ),
            NameError::Trailing => ApiError::new(
                StatusCode::BAD_REQUEST,
                "NAME_TRAILING",
                "Windows names can't end with a dot or a space.",
            ),
        }
    }
}

pub(crate) fn name_taken(name: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "NAME_TAKEN",
        format!("An item named {name} already exists here."),
    )
}

fn shown_char(c: char) -> String {
    if c.is_control() {
        format!("U+{:04X}", u32::from(c))
    } else {
        c.to_string()
    }
}

const WINDOWS_NOT_ALLOWED: &[char] = &['\\', '/', ':', '*', '?', '"', '<', '>', '|'];

const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

fn not_allowed(os: Os, c: char) -> bool {
    match os {
        Os::Windows => u32::from(c) < 0x20 || WINDOWS_NOT_ALLOWED.contains(&c),
        Os::Linux => c == '/' || c == '\0',
    }
}

/// Windows keeps a device name whatever comes after its first dot: `con.tar.gz` is `CON` too.
fn is_reserved(os: Os, name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    os == Os::Windows && RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem))
}

fn ends_badly(os: Os, name: &str) -> bool {
    os == Os::Windows && (name.ends_with('.') || name.ends_with(' '))
}

pub fn check(os: Os, name: &str) -> Result<(), NameError> {
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name == "." || name == ".." {
        return Err(NameError::Invalid(Vec::new()));
    }
    let mut bad: Vec<char> = Vec::new();
    for c in name.chars().filter(|&c| not_allowed(os, c)) {
        if !bad.contains(&c) {
            bad.push(c);
        }
    }
    if !bad.is_empty() {
        return Err(NameError::Invalid(bad));
    }
    if is_reserved(os, name) {
        return Err(NameError::Reserved);
    }
    if ends_badly(os, name) {
        return Err(NameError::Trailing);
    }
    Ok(())
}

pub(crate) fn sanitize(os: Os, name: &str) -> String {
    let mut out: Vec<char> = name
        .chars()
        .map(|c| if not_allowed(os, c) { '_' } else { c })
        .collect();
    if os == Os::Windows {
        for c in out.iter_mut().rev() {
            if *c != '.' && *c != ' ' {
                break;
            }
            *c = '_';
        }
    }
    let mut out: String = out.into_iter().collect();
    if is_reserved(os, &out) {
        let at = out.find('.').unwrap_or(out.len());
        out.insert(at, '_');
    }
    out
}

pub(crate) fn keep_both(name: &str, is_dir: bool, taken: &dyn Fn(&str) -> bool) -> String {
    let (stem, ext) = match name.rfind('.') {
        Some(at) if !is_dir && at > 0 => name.split_at(at),
        _ => (name, ""),
    };
    let mut n: u64 = 1;
    loop {
        let candidate = format!("{stem} ({n}){ext}");
        if !taken(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests;
