use crate::paths;
use crate::store::atomic_json;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Mutex;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct AppConfig {
  pub sdk_path: Option<String>,
  pub default_api_level: Option<u8>,
  /// Local API and MCP server. Defaulted, so a `config.json` written before
  /// the field existed still loads.
  #[serde(default)]
  pub api: crate::api::ApiConfig,
}

pub struct ConfigStore {
  config: Mutex<AppConfig>,
  /// Why the last load was not clean. Kept, because the store loads before
  /// the logger exists, so a warning logged then is lost.
  load_warning: Option<String>,
}

impl ConfigStore {
  pub fn load() -> Self {
    Self::load_from(&paths::config_file(), &paths::sdk_dir())
  }

  /// [`Self::load`] from explicit paths, so the recovery is testable.
  fn load_from(path: &Path, managed_sdk: &Path) -> Self {
    // Through the same crash-safe reader as `devices.json`: a file that does
    // not parse falls back to its backup, and is kept under another name
    // either way, instead of turning into defaults with no word said.
    let (loaded, warning) =
      atomic_json::load_json::<AppConfig>(path, &atomic_json::now_stamp()).into_parts();
    let warning = warning.map(|w| format!("config.json {w}"));
    if let Some(warning) = &warning {
      log::error!("{warning}");
    }
    let mut cfg = loaded.unwrap_or_default();
    let repaired = repair_sdk_path(&mut cfg, managed_sdk);
    let store = Self {
      config: Mutex::new(cfg),
      load_warning: warning,
    };
    // Only rewrite a file that exists: a fresh install has no config yet.
    if repaired && path.is_file() {
      log::info!("config.json named an SDK outside EmuFleet; it now names the managed SDK");
      store.save_to(path);
    }
    store
  }

  /// Why the last load was not clean, if it was not.
  pub fn load_warning(&self) -> Option<&str> {
    self.load_warning.as_deref()
  }

  fn save_to_disk(&self) {
    self.save_to(&paths::config_file());
  }

  /// Write atomically: a crash mid-write leaves the old file or the new one,
  /// never a truncated one that would reset the settings at the next launch.
  fn save_to(&self, path: &Path) {
    let Ok(cfg) = self.config.lock().map(|cfg| cfg.clone()) else {
      return;
    };
    if let Err(error) = atomic_json::write_json(path, &cfg) {
      log::error!("could not save config.json: {error}");
    }
  }

  pub fn get(&self) -> AppConfig {
    self.config.lock().map(|c| c.clone()).unwrap_or_default()
  }

  /// Record the SDK path. Anything but the managed SDK is replaced by it.
  pub fn set_sdk_path(&self, sdk_path: Option<String>) {
    if let Ok(mut cfg) = self.config.lock() {
      cfg.sdk_path = sdk_path;
      repair_sdk_path(&mut cfg, &paths::sdk_dir());
    }
    self.save_to_disk();
  }

  /// Change any field and write the result to disk.
  pub fn update(&self, change: impl FnOnce(&mut AppConfig)) {
    if let Ok(mut cfg) = self.config.lock() {
      change(&mut cfg);
    }
    self.save_to_disk();
  }
}

/// Make `sdk_path` name the managed SDK, or nothing.
///
/// EmuFleet only ever uses its own SDK (`sdk::detect_sdk` reads
/// `paths::sdk_dir()` and nothing else). A stored value that names another
/// place is a leftover: the pre-rename `voidhum` root, an Android Studio SDK
/// such as `~/Library/Android/sdk`, or a directory that has since been
/// deleted. Left in place it misleads anything that reads the file. Returns
/// whether the value changed.
pub fn repair_sdk_path(cfg: &mut AppConfig, managed: &Path) -> bool {
  match cfg.sdk_path.as_deref() {
    None => false,
    Some(stored) if Path::new(stored) == managed => false,
    Some(_) => {
      cfg.sdk_path = Some(managed.to_string_lossy().into_owned());
      true
    }
  }
}

#[cfg(test)]
mod tests {
  use super::{AppConfig, repair_sdk_path};
  use std::path::Path;

  // The update is a no-op today; it keeps this compiling when `AppConfig`
  // gains a field.
  #[allow(clippy::needless_update)]
  fn with(path: Option<&str>) -> AppConfig {
    AppConfig {
      sdk_path: path.map(str::to_string),
      default_api_level: Some(34),
      ..AppConfig::default()
    }
  }

  #[test]
  fn a_foreign_sdk_path_is_replaced_by_the_managed_one() {
    let managed = Path::new("/Users/u/Library/Application Support/emufleet/sdk");
    for foreign in [
      "/Users/u/Library/Application Support/voidhum/sdk",
      "/Users/u/Library/Android/sdk",
      "/opt/android-sdk",
      "/nowhere/that/exists",
    ] {
      let mut cfg = with(Some(foreign));
      assert!(repair_sdk_path(&mut cfg, managed), "{foreign}");
      assert_eq!(cfg.sdk_path.as_deref(), managed.to_str());
      assert_eq!(cfg.default_api_level, Some(34), "other fields survive");
    }
  }

  #[test]
  fn the_managed_path_and_no_path_are_left_alone() {
    let managed = Path::new("/data/emufleet/sdk");
    let mut cfg = with(Some("/data/emufleet/sdk/"));
    assert!(!repair_sdk_path(&mut cfg, managed));
    let mut cfg = with(None);
    assert!(!repair_sdk_path(&mut cfg, managed));
    assert_eq!(cfg.sdk_path, None);
  }

  /// L19: a truncated `config.json` used to reset the API settings in
  /// silence. It now comes back from the backup, with a warning.
  #[test]
  fn a_broken_config_comes_back_from_its_backup_and_says_so() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let path = dir.path().join("config.json");
    let managed = dir.path().join("sdk");
    {
      let store = super::ConfigStore::load_from(&path, &managed);
      store.config.lock().expect("lock").default_api_level = Some(35);
      store.save_to(&path);
      store.config.lock().expect("lock").default_api_level = Some(36);
      store.save_to(&path);
    }
    std::fs::write(&path, b"{\"default_api_level\": 3").expect("truncate");

    let store = super::ConfigStore::load_from(&path, &managed);
    assert_eq!(store.get().default_api_level, Some(35), "the backup wins");
    assert!(
      store
        .load_warning()
        .is_some_and(|w| w.starts_with("config.json")),
      "the warning is kept for the log"
    );
    let kept = std::fs::read_dir(dir.path())
      .expect("list")
      .flatten()
      .any(|entry| entry.file_name().to_string_lossy().contains("corrupt"));
    assert!(kept, "the broken file is kept for the user");
  }
}
