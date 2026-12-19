//! `keymaps.json`: every profile and the hint setting.

use super::{EXPORT_VERSION, Exported, Keymaps, Profile, Settings};
use crate::store::atomic_json;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The largest profile file an import reads.
const MAX_IMPORT_BYTES: u64 = 1024 * 1024;

#[derive(Default)]
struct Inner {
  keymaps: Keymaps,
  path: Option<PathBuf>,
}

/// The profiles, loaded on first use and written on each change.
#[derive(Default)]
pub struct Store {
  inner: Mutex<Inner>,
}

impl Store {
  /// Point the store at its file and load it. The same path again does
  /// nothing; a new path loads again, which is what a test wants.
  pub fn attach(&self, path: PathBuf) -> Option<String> {
    let mut inner = self.lock();
    if inner.path.as_ref() == Some(&path) {
      return None;
    }
    let (loaded, warning) =
      atomic_json::load_json::<Keymaps>(&path, &atomic_json::now_stamp()).into_parts();
    inner.keymaps = loaded.unwrap_or_default();
    inner.path = Some(path);
    warning.map(|w| format!("keymaps.json {w}"))
  }

  pub fn all(&self) -> Keymaps {
    self.lock().keymaps.clone()
  }

  pub fn get(&self, id: &str) -> Option<Profile> {
    self
      .lock()
      .keymaps
      .profiles
      .iter()
      .find(|profile| profile.id == id)
      .cloned()
  }

  /// Add or replace a profile. An empty id gets a new one.
  pub fn save(&self, profile: Profile, now: String) -> Result<Profile, String> {
    let mut profile = profile.checked()?;
    if profile.id.trim().is_empty() {
      profile.id = uuid::Uuid::new_v4().to_string();
    }
    profile.updated_at = now;
    let mut inner = self.lock();
    let profiles = &mut inner.keymaps.profiles;
    match profiles.iter_mut().find(|p| p.id == profile.id) {
      Some(slot) => *slot = profile.clone(),
      None => profiles.push(profile.clone()),
    }
    persist(&inner)?;
    Ok(profile)
  }

  pub fn delete(&self, id: &str) -> Result<(), String> {
    let mut inner = self.lock();
    let before = inner.keymaps.profiles.len();
    inner.keymaps.profiles.retain(|profile| profile.id != id);
    if inner.keymaps.profiles.len() == before {
      return Err("This profile was already deleted.".to_string());
    }
    persist(&inner)
  }

  pub fn set_settings(&self, settings: Settings) -> Result<Settings, String> {
    let mut inner = self.lock();
    inner.keymaps.settings = settings;
    persist(&inner)?;
    Ok(settings)
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
    self.inner.lock().unwrap_or_else(|e| e.into_inner())
  }
}

fn persist(inner: &Inner) -> Result<(), String> {
  let Some(path) = &inner.path else {
    return Err("The keymap store has no file.".to_string());
  };
  atomic_json::write_json(path, &inner.keymaps)
}

/// The process-wide store, attached to `keymaps.json` in the data folder.
pub fn store() -> &'static Store {
  static STORE: OnceLock<Store> = OnceLock::new();
  let store = STORE.get_or_init(Store::default);
  if let Some(warning) = store.attach(crate::paths::config_dir().join("keymaps.json")) {
    log::error!("{warning}");
  }
  store
}

/// Write one profile to a file someone can import.
pub fn export(profile: &Profile, path: &Path) -> Result<(), String> {
  let file = Exported {
    emufleet_keymap: EXPORT_VERSION,
    profile: profile.clone(),
  };
  let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
  std::fs::write(path, text).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

/// Read a profile from an exported file. It gets a new id. A profile with no
/// app is bound to `device_id`, the device it is imported on.
pub fn import(path: &Path, device_id: Option<String>) -> Result<Profile, String> {
  let size = std::fs::metadata(path)
    .map_err(|e| format!("Could not read {}: {e}", path.display()))?
    .len();
  if size > MAX_IMPORT_BYTES {
    return Err("This file is too large to be a keymap profile.".to_string());
  }
  let text =
    std::fs::read_to_string(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
  parse_import(&text, device_id)
}

fn parse_import(text: &str, device_id: Option<String>) -> Result<Profile, String> {
  let file: Exported =
    serde_json::from_str(text).map_err(|e| format!("This is not a keymap profile: {e}"))?;
  if file.emufleet_keymap > EXPORT_VERSION {
    return Err("This profile is from a newer EmuFleet. Update EmuFleet first.".to_string());
  }
  let mut profile = file.profile;
  profile.id = String::new();
  profile.device_id = if profile.package.is_some() {
    None
  } else {
    device_id
  };
  profile.checked()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::keymap::{Action, Control, Hints};

  fn sample() -> Profile {
    Profile {
      id: String::new(),
      name: "Runner".to_string(),
      package: Some("com.example.run".to_string()),
      device_id: None,
      controls: vec![Control {
        id: "jump".to_string(),
        x: 0.5,
        y: 0.5,
        key: Some("Space".to_string()),
        pad: None,
        action: Action::Tap,
      }],
      updated_at: String::new(),
    }
  }

  #[test]
  fn profiles_are_saved_replaced_and_deleted_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keymaps.json");
    let store = Store::default();
    assert!(store.attach(path.clone()).is_none());

    let saved = store.save(sample(), "t1".to_string()).unwrap();
    assert!(!saved.id.is_empty());
    let mut renamed = saved.clone();
    renamed.name = "Runner 2".to_string();
    store.save(renamed, "t2".to_string()).unwrap();
    store.set_settings(Settings { hints: Hints::Fade }).unwrap();

    let again = Store::default();
    again.attach(path);
    let all = again.all();
    assert_eq!(all.profiles.len(), 1);
    assert_eq!(all.profiles[0].name, "Runner 2");
    assert_eq!(all.profiles[0].updated_at, "t2");
    assert_eq!(all.settings.hints, Hints::Fade);

    again.delete(&saved.id).unwrap();
    assert!(again.delete(&saved.id).is_err());
    assert!(again.all().profiles.is_empty());
  }

  #[test]
  fn an_export_imports_as_a_new_profile() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("runner.json");
    let mut original = sample();
    original.id = "old".to_string();
    export(&original, &path).unwrap();
    let imported = import(&path, Some("dev".to_string())).unwrap();
    assert!(imported.id.is_empty());
    assert_eq!(imported.device_id, None);
    assert_eq!(imported.controls, original.controls);

    let mut fallback = sample();
    fallback.package = None;
    fallback.device_id = Some("elsewhere".to_string());
    export(&fallback, &path).unwrap();
    let bound = import(&path, Some("dev".to_string())).unwrap();
    assert_eq!(bound.device_id.as_deref(), Some("dev"));

    assert!(parse_import("{}", None).is_err());
    assert!(parse_import(r#"{"emufleetKeymap":9,"profile":{}}"#, None).is_err());
  }
}
