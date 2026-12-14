//! Helpers for tests in this crate and the ones using it (`hub-cli`, `hub-core`, `xtask`). Only
//! built with the `test-hooks` feature. `fake_release` serves a fake Release over HTTP; `signer`
//! signs one with a test key; `scripts` renders the install scripts to download from it; `release`
//! publishes a signed release on it.

pub mod fake_release;
pub mod release;
pub mod scripts;
pub mod signer;
