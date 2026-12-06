fn main() {
    let attributes = tauri_build::Attributes::new()
        .app_manifest(tauri_build::AppManifest::new().commands(&["hub_state", "hub_update"]));
    if let Err(e) = tauri_build::try_build(attributes) {
        panic!("{e:#}");
    }
}
