use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::HostError;

pub(super) fn needed<'a, T>(
    answer: &'a Value,
    place: &str,
    pointer: &str,
    read: impl FnOnce(&'a Value) -> Option<T>,
) -> Result<T, HostError> {
    let found = answer.pointer(pointer).and_then(read);
    found.ok_or_else(|| {
        let path = pointer.replace('/', ".");
        HostError::Unreachable(format!("the answer has no {place}{path}"))
    })
}

pub(super) fn unix_seconds(time: &Value) -> Option<i64> {
    let time = OffsetDateTime::parse(time.as_str()?, &Rfc3339).ok()?;
    Some(time.unix_timestamp())
}
