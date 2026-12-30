use hub_mask::{is_dropped_control, is_email};

const MAX_EMAIL_CHARS: usize = 320;

#[cfg(test)]
mod tests;

pub fn clean_email(raw: &str) -> Option<String> {
    let email = raw.trim();
    if email.chars().count() > MAX_EMAIL_CHARS {
        return None;
    }
    if email
        .chars()
        .any(|c| is_dropped_control(c) || matches!(c, '\t' | '\n' | '\r'))
    {
        return None;
    }
    is_email(email).then(|| email.to_string())
}
