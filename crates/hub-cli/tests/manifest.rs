//! The Windows executable carries the manifest that keeps a background core without a console
//! window (`build.rs`). There is no `mt.exe` to read it back, so the bytes are searched.

#[cfg(windows)]
#[test]
fn the_executable_embeds_console_allocation_policy_detached() {
    let bytes = std::fs::read(env!("CARGO_BIN_EXE_alweice-hub")).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    let at = text
        .find("consoleAllocationPolicy")
        .expect("no consoleAllocationPolicy in alweice-hub.exe");
    let around = &text[at..(at + 200).min(text.len())];
    assert!(around.contains(">detached</"), "{around}");
}

#[cfg(not(windows))]
#[test]
fn no_manifest_outside_windows() {
    let bytes = std::fs::read(env!("CARGO_BIN_EXE_alweice-hub")).unwrap();
    assert!(
        !String::from_utf8_lossy(&bytes).contains("consoleAllocationPolicy"),
        "a manifest in a non-Windows executable"
    );
}
