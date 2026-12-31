use std::env::consts::OS;

#[test]
fn the_release_builds_the_assets_this_os_asks_for() {
    let workflow = include_str!("../../../.github/workflows/release.yml");
    let values = |key: &str| -> Vec<&str> {
        let lines = workflow.lines().map(str::trim);
        lines.filter_map(|line| line.strip_prefix(key)).collect()
    };
    let (targets, assets) = (values("target: "), values("asset: "));
    assert_eq!(targets.len(), assets.len());
    let mut of_this_os = 0;
    for (target, asset) in targets.iter().zip(assets) {
        if target.contains(OS) {
            let arch = target.split('-').next().unwrap();
            assert_eq!(super::os::release_asset_name(arch), Some(asset));
            of_this_os += 1;
        }
    }
    assert!(of_this_os > 0, "{targets:?}");
}
