//! The plugins the Hub offers its agents (PRD-53): the addresses marketplaces come from, what a
//! marketplace offers, what a plugin holds, packing one for the Hub's own marketplace, the
//! store, and the API of it all.
//!
//! [`market`], [`inspect`] and [`package`] only touch files and block: call them in
//! `spawn_blocking`. What comes from a marketplace is not trusted; nothing in it is ever run.

pub mod address;
mod agents;
pub(crate) mod api;
mod backups;
mod checks;
mod fill;
pub(crate) mod folder;
pub mod git;
mod hub_list;
pub mod inspect;
mod installed;
mod list;
pub mod market;
mod marketplaces;
mod moves;
mod outside;
mod own_copies;
pub mod package;
mod pending;
#[cfg_attr(not(test), expect(dead_code))]
mod project_git;
#[cfg_attr(not(test), expect(dead_code))]
mod project_place;
mod project_sync;
mod project_view;
pub(crate) mod projects;
mod removals;
pub(crate) mod service;
mod settings;
mod settle;
mod switch_folders;
mod updates;
