//! Helpers for tests in this crate and the ones using it (`hub-cli`, `xtask`). Only built with the
//! `test-hooks` feature. `fake_release` serves a fake Release over HTTP; `signer` signs one with a
//! test key.

pub mod fake_release;
pub mod signer;
