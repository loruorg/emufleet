//! `config.json`: the settings that the backend needs.

use crate::api::ApiConfig;
use crate::paths;
use crate::store::atomic_json;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct AppConfig {
  /// Local API and MCP server.
  #[serde(default)]
  pub api: ApiConfig,
}

pub struct ConfigStore {
  path: PathBuf,
  config: Mutex<AppConfig>,
  /// Why the last load was not clean. Kept, because the store loads before
  /// the logger exists, so a warning logged then is lost.
  load_warning: Option<String>,
}

impl ConfigStore {
  pub fn load() -> Self {
    Self::load_from(&paths::config_file())
  }

  /// A file that does not parse falls back to its backup, and is kept under
  /// another name either way.
  fn load_from(path: &Path) -> Self {
    let (loaded, warning) =
      atomic_json::load_json::<AppConfig>(path, &atomic_json::now_stamp()).into_parts();
    let warning = warning.map(|w| format!("config.json {w}"));
    if let Some(warning) = &warning {
      log::error!("{warning}");
    }
    Self {
      path: path.to_path_buf(),
      config: Mutex::new(loaded.unwrap_or_default()),
      load_warning: warning,
    }
  }

  /// Why the last load was not clean, if it was not.
  pub fn load_warning(&self) -> Option<&str> {
    self.load_warning.as_deref()
  }

  pub fn get(&self) -> AppConfig {
    self.config.lock().map(|c| c.clone()).unwrap_or_default()
  }

  /// Change any field and write the result to disk. The write is atomic: a
  /// crash leaves the old file or the new one.
  pub fn update(&self, change: impl FnOnce(&mut AppConfig)) {
    let Ok(mut config) = self.config.lock() else {
      return;
    };
    change(&mut config);
    if let Err(error) = atomic_json::write_json(&self.path, &*config) {
      log::error!("could not save config.json: {error}");
    }
  }
}

#[cfg(test)]
mod tests {
  use super::ConfigStore;

  #[test]
  fn a_broken_config_comes_back_from_its_backup_and_says_so() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let path = dir.path().join("config.json");
    let store = ConfigStore::load_from(&path);
    for port in [50001, 50002] {
      store.update(|config| config.api.port = port);
    }
    std::fs::write(&path, b"{\"api\": {\"port\": 3").expect("truncate");

    let store = ConfigStore::load_from(&path);
    assert_eq!(store.get().api.port, 50001, "the backup wins");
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
