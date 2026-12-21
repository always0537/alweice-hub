//! Running one transfer (C3a): each end as a [`side::Side`], this machine's ([`local`]) or
//! another's ([`remote`]).

pub(crate) mod local;
pub(crate) mod remote;
pub(crate) mod side;

#[cfg(test)]
mod tests;
