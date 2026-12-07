//! Embeds `windows/alweice-hub.manifest` in `alweice-hub.exe` when building for Windows. Its
//! `consoleAllocationPolicy=detached` (Windows 11 24H2 and later) gives the process no console
//! when it is started from Explorer, a Run value or `Start-Process`, and attaches it to the
//! console of a terminal that runs it, as usual. The target is read from
//! `CARGO_CFG_TARGET_OS` (the OS this build script runs on may differ).

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo"))
        .join("windows")
        .join("alweice-hub.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
}
