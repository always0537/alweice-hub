//! What plugins are, before any agent installs them (PRD-53): the addresses marketplaces come
//! from, what a marketplace offers, what a plugin holds, and packing one for the Hub's own
//! marketplace, the store.
//!
//! Everything here only touches files and blocks: call it in `spawn_blocking`. What comes from a
//! marketplace is not trusted; nothing in it is ever run.

pub mod address;
mod folder;
pub mod inspect;
pub mod market;
pub mod package;
