//! Where the hub keeps its files. Only computes paths; creates nothing.

use std::path::{Path, PathBuf};

use hub_platform::{Platform, PlatformError};

/// HUB_DATA_DIR when set, otherwise `<home>/.alweice-hub`.
pub fn data_dir(p: &Platform) -> Result<PathBuf, PlatformError> {
    match &p.data_dir_override {
        Some(dir) => Ok(dir.clone()),
        None => Ok(p.paths.home()?.join(".alweice-hub")),
    }
}

pub fn log_file(p: &Platform) -> Result<PathBuf, PlatformError> {
    Ok(log_file_in(&data_dir(p)?))
}

pub fn log_file_in(data_dir: &Path) -> PathBuf {
    data_dir.join("logs").join("hub.log")
}

pub fn runtime_dir(p: &Platform) -> Result<PathBuf, PlatformError> {
    Ok(data_dir(p)?.join("runtime"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_platform::FakeState;

    #[test]
    fn defaults_to_home() {
        let home = PathBuf::from("home");
        let p = Platform::fake(FakeState::new(home.clone()));
        let root = home.join(".alweice-hub");
        assert_eq!(data_dir(&p).unwrap(), root);
        assert_eq!(log_file(&p).unwrap(), root.join("logs").join("hub.log"));
        assert_eq!(runtime_dir(&p).unwrap(), root.join("runtime"));
    }

    #[test]
    fn override_is_the_root() {
        let dir = PathBuf::from("tmp-data");
        let p = Platform::fake(FakeState::new(PathBuf::from("home")).with_data_dir(dir.clone()));
        assert_eq!(data_dir(&p).unwrap(), dir);
        assert_eq!(log_file(&p).unwrap(), dir.join("logs").join("hub.log"));
        assert_eq!(runtime_dir(&p).unwrap(), dir.join("runtime"));
    }
}
