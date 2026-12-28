//! File transfers between machines (PRD-39): the engine on this machine that runs one transfer
//! from machine X to machine Y file by file ([`run`]), and its wait for a machine that cannot be
//! used ([`wait`]). Either end is this machine or a remote one; a transfer between two remote
//! machines goes through this one (decision 9).

pub(crate) mod api;
#[cfg(test)]
pub(crate) mod fake;
pub(crate) mod plan;
pub(crate) mod push;
pub(crate) mod queue;
pub(crate) mod run;
#[cfg(feature = "test-hooks")]
pub(crate) mod testing;
pub(crate) mod wait;

/// A transfer's id: a ULID. Its files' ids are `<id>-<seq>`.
pub(crate) type TransferId = String;
