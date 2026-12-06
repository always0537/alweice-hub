//! Printing that never panics: `alweice-hubw` has no console, so stdout and stderr may not exist.

use std::io::Write;

pub fn out(text: &str) {
    let _ = writeln!(std::io::stdout(), "{text}");
}

pub fn err(text: &str) {
    let _ = writeln!(std::io::stderr(), "{text}");
}

/// Prints without adding a newline.
pub fn out_raw(text: &str) {
    let _ = write!(std::io::stdout(), "{text}");
}

pub fn err_raw(text: &str) {
    let _ = write!(std::io::stderr(), "{text}");
}
