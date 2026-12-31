const SHOWN_CHARS: usize = 300;

pub(crate) fn fit_to_show(text: &str) -> String {
    let spaced = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let shown = spaced.chars().filter(|c| !c.is_control());
    shown.take(SHOWN_CHARS).collect()
}

pub(crate) fn url_within(url: &str, domain: &str) -> Option<String> {
    let host = url
        .strip_prefix("https://")?
        .split(['/', '?', '#'])
        .next()?;
    let is_plain = !url.contains(|c: char| c.is_whitespace() || c.is_control() || c == '\\');
    (host == domain && is_plain).then(|| url.to_string())
}

#[cfg(test)]
mod tests;
