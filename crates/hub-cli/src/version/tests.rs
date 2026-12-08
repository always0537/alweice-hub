#[cfg(feature = "test-hooks")]
#[test]
fn sidecar_names_lists_every_test_sidecar() {
    use super::sidecar_names;
    let exe = std::path::Path::new("bin").join("alweice-hub");
    let names: Vec<String> = sidecar_names(&exe)
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let exe = exe.to_string_lossy();
    let expected: Vec<String> = [
        "test-version",
        "test-fail-serve",
        "test-latest-url",
        "test-update-key",
        "test-check-delay",
        "test-bump-db",
    ]
    .iter()
    .map(|e| format!("{exe}.{e}"))
    .collect();
    assert_eq!(names, expected);
}
