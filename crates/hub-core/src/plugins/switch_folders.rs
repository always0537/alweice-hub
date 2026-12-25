//! The folders an agent that takes no plugin switches is given instead (ADR-54-2): for every
//! installed plugin, `on/<name>` holds it and `off/<name>` excludes it. They belong to no project
//! and every session shares them, so nothing is copied when an agent starts.
//!
//! Everything here blocks. What changes a folder is called with the shelf written
//! ([`super::service::Inner::write_shelf`]).

use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use hub_agent::plugins::{MARKER_FILE, PluginDriver};
use serde_json::json;

use super::package::{self, Installed, TMP, Tmp};
use super::service::{move_folder, patiently, remove_folder};
use crate::files::manage::place::{EntryKind, children, walk_no_follow};
use crate::files::trash::remove_item;

const ON: &str = "on";
const OFF: &str = "off";

/// What [`PluginDriver::convert`] adds, and without which the agent does not load the plugin.
const CONVERTED: &str = "plugin.json";

pub(super) struct SwitchFolders {
    pub root: PathBuf,
    pub store: PathBuf,
}

impl SwitchFolders {
    fn on(&self, name: &str) -> PathBuf {
        self.root.join(ON).join(name)
    }

    fn off_file(&self, name: &str) -> PathBuf {
        let folder = self.root.join(OFF).join(name);
        folder.join(".agents").join("plugins.json")
    }

    pub fn has_on(&self, name: &str) -> bool {
        plugin_in(&self.on(name), name).join(CONVERTED).is_file()
    }

    /// Whether the folder that turns `name` off does so: an agent can change it.
    pub fn has_off(&self, name: &str) -> bool {
        let (file, text) = (self.off_file(name), off_text(name));
        // Looked at before it is read: it could be anything by now.
        fs::symlink_metadata(&file).is_ok_and(|m| m.is_file() && m.len() == text.len() as u64)
            && fs::read(&file).is_ok_and(|bytes| bytes == text.as_bytes())
    }

    /// Whether the folder that turns `name` on is there, but not from the packing the store holds
    /// now. A missing one is made when it is needed.
    pub fn has_old_on(&self, name: &str) -> bool {
        fs::symlink_metadata(self.on(name)).is_ok() && !self.is_current(name)
    }

    pub fn make(&self, name: &str, driver: &dyn PluginDriver) -> Result<(), String> {
        let on = self.make_on(name, driver);
        self.make_off(name).and(on)
    }

    /// Makes the folder that turns `name` on from what the store holds now. One that is there is
    /// replaced, or stays as it is when it cannot be.
    pub fn make_on(&self, name: &str, driver: &dyn PluginDriver) -> Result<(), String> {
        let failed = |e: io::Error| format!("cannot make the folder of {name}: {e}");
        let to = self.on(name);
        fs::create_dir_all(self.root.join(ON)).map_err(failed)?;
        let tmp = Tmp::new(&self.root);
        let plugin = plugin_in(&tmp.0, name);
        copy_folder(&package::folder(&self.store, name), &plugin)?;
        driver
            .convert(&plugin, &plugin_in(&to, name))
            .map_err(|e| e.message)?;

        let old = Tmp::new(&self.root);
        let is_there = fs::symlink_metadata(&to).is_ok();
        if is_there {
            move_folder(&to, &old.0).map_err(failed)?;
        }
        move_folder(&tmp.0, &to).map_err(|e| {
            if is_there {
                let _ = move_folder(&old.0, &to);
            }
            failed(e)
        })
    }

    pub fn make_off(&self, name: &str) -> Result<(), String> {
        let file = self.off_file(name);
        let make = || {
            if let Some(folder) = file.parent() {
                fs::create_dir_all(folder)?;
            }
            let tmp = Tmp::new(&self.root);
            fs::write(&tmp.0, off_text(name))?;
            if fs::symlink_metadata(&file).is_ok_and(|m| !m.is_file()) {
                remove_item(&file)?;
            }
            patiently(|| fs::rename(&tmp.0, &file))
        };
        make().map_err(|e| format!("cannot write {}: {e}", file.display()))
    }

    /// Removes both folders of `name`. One in use stays whole until the next start.
    pub fn remove(&self, name: &str) {
        for kind in [ON, OFF] {
            let gone = Tmp::new(&self.root);
            if move_folder(&self.root.join(kind).join(name), &gone.0).is_ok() {
                let _ = remove_folder(&gone.0);
            }
        }
    }

    /// Leaves the folders of the plugins `installed` and no others, when the core starts. What
    /// is missing or from an earlier packing is only made with a `driver`, the one the folders
    /// are for. What could not be made.
    pub fn tidy(&self, installed: &[Installed], driver: Option<&dyn PluginDriver>) -> Vec<String> {
        for left in children(&self.root).unwrap_or_default() {
            if left.to_string_lossy().starts_with(TMP) {
                let _ = remove_item(&self.root.join(left));
            }
        }
        let is_installed =
            |name: &OsStr| installed.iter().any(|p| name == p.marker.plugin.as_str());
        for kind in [ON, OFF].map(|kind| self.root.join(kind)) {
            for name in children(&kind).unwrap_or_default() {
                if !is_installed(&name) {
                    let _ = remove_item(&kind.join(name));
                }
            }
        }
        let Some(driver) = driver else {
            return Vec::new();
        };
        let mut failed = Vec::new();
        for name in installed.iter().map(|plugin| &plugin.marker.plugin) {
            if !self.is_current(name) {
                failed.extend(self.make_on(name, driver).err());
            }
            if !self.has_off(name) {
                failed.extend(self.make_off(name).err());
            }
        }
        failed
    }

    /// Whether the folder that turns `name` on is from the packing the store holds now.
    pub fn is_current(&self, name: &str) -> bool {
        let marker = |folder: PathBuf| fs::read(folder.join(MARKER_FILE)).ok();
        let packed = marker(package::folder(&self.store, name));
        self.has_on(name) && packed.is_some() && marker(plugin_in(&self.on(name), name)) == packed
    }
}

fn plugin_in(folder: &Path, name: &str) -> PathBuf {
    folder.join(".agents").join("plugins").join(name)
}

fn off_text(name: &str) -> String {
    json!({ "exclude": [name] }).to_string()
}

fn copy_folder(from: &Path, to: &Path) -> Result<(), String> {
    for item in walk_no_follow(from) {
        let item = item.map_err(|e| format!("cannot read {}: {e}", from.display()))?;
        let to = match item.rel.as_str() {
            "" => to.to_path_buf(),
            rel => to.join(rel),
        };
        match item.kind {
            EntryKind::Dir => fs::create_dir_all(&to),
            EntryKind::File => package::copy(&item.path, &to),
            // The store holds none: someone put it there.
            EntryKind::Link | EntryKind::Other => Err(ErrorKind::InvalidInput.into()),
        }
        .map_err(|e| format!("cannot copy {}: {e}", item.path.display()))?;
    }
    Ok(())
}
