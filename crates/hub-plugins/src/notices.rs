//! What the user is to be told of the plugins that update themselves (PRD-67).

use super::auto::{Found, Looked};
use super::service::Held;

/// A batch is over: what the checks had `found` before it, and what became of its plugins.
pub(super) fn hand_over(held: &mut Held, found: Found, looked: Vec<Looked>) {
    held.auto.last = Some((found, looked));
}
