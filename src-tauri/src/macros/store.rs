//! The macro library: one JSON file in the data folder, `macros.json`.
//!
//! Written through [`crate::store::atomic_json`], so a crash cannot leave
//! half a file, and an unreadable file is kept aside rather than replaced.

use super::model::{Macro, Step, check_macro};
use crate::store::atomic_json;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// The file name in the data folder.
pub const FILE_NAME: &str = "macros.json";

/// What an export file holds: one macro, with a version for later formats.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportFile {
  pub emufleet_macro: u32,
  pub name: String,
  #[serde(default)]
  pub shortcut: Option<String>,
  pub steps: Vec<Step>,
}

/// The version of [`ExportFile`] this build writes.
pub const EXPORT_VERSION: u32 = 1;

/// What a save takes: a new macro has no id.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
  #[serde(default)]
  pub id: Option<String>,
  pub name: String,
  pub steps: Vec<Step>,
  #[serde(default)]
  pub shortcut: Option<String>,
}

#[derive(Default)]
struct Inner {
  macros: BTreeMap<String, Macro>,
  path: Option<PathBuf>,
}

#[derive(Default)]
pub struct Library {
  inner: Mutex<Inner>,
}

impl Library {
  /// Point the library at its file and load it. The same path again does
  /// nothing.
  pub fn attach(&self, path: PathBuf) -> Option<String> {
    let mut inner = self.lock();
    if inner.path.as_ref() == Some(&path) {
      return None;
    }
    let load: atomic_json::Load<BTreeMap<String, Macro>> =
      atomic_json::load_json(&path, &atomic_json::now_stamp());
    let (loaded, warning) = load.into_parts();
    inner.macros = loaded.unwrap_or_default();
    inner.path = Some(path);
    warning.map(|w| format!("{FILE_NAME} {w}"))
  }

  /// Every macro, by name.
  pub fn list(&self) -> Vec<Macro> {
    let mut all: Vec<Macro> = self.lock().macros.values().cloned().collect();
    all.sort_by(|a, b| {
      a.name
        .to_lowercase()
        .cmp(&b.name.to_lowercase())
        .then(a.id.cmp(&b.id))
    });
    all
  }

  pub fn get(&self, id: &str) -> Option<Macro> {
    self.lock().macros.get(id).cloned()
  }

  /// A macro by id, or by its exact name when no id matches.
  pub fn find(&self, id_or_name: &str) -> Option<Macro> {
    let inner = self.lock();
    inner.macros.get(id_or_name).cloned().or_else(|| {
      inner
        .macros
        .values()
        .find(|m| m.name == id_or_name)
        .cloned()
    })
  }

  /// Create a macro, or replace one with the same id.
  pub fn save(&self, draft: Draft, now: &str) -> Result<Macro, String> {
    check_macro(&draft.name, &draft.steps)?;
    let shortcut = draft
      .shortcut
      .map(|s| s.trim().to_string())
      .filter(|s| !s.is_empty());
    let mut inner = self.lock();
    if let Some(shortcut) = &shortcut
      && let Some(other) = inner
        .macros
        .values()
        .find(|m| m.shortcut.as_ref() == Some(shortcut) && Some(&m.id) != draft.id.as_ref())
    {
      return Err(format!("{} already uses {shortcut}.", other.name));
    }
    let (id, created_at) = match draft.id.as_ref().and_then(|id| inner.macros.get(id)) {
      Some(existing) => (existing.id.clone(), existing.created_at.clone()),
      None => match draft.id {
        Some(id) => {
          return Err(format!(
            "There is no macro {id:?}. It may have been deleted."
          ));
        }
        None => (uuid::Uuid::new_v4().to_string(), now.to_string()),
      },
    };
    let saved = Macro {
      id: id.clone(),
      name: draft.name.trim().to_string(),
      steps: draft.steps,
      shortcut,
      created_at,
      updated_at: now.to_string(),
    };
    let before = inner.macros.insert(id.clone(), saved.clone());
    if let Err(error) = persist(&inner) {
      match before {
        Some(old) => inner.macros.insert(id, old),
        None => inner.macros.remove(&id),
      };
      return Err(error);
    }
    Ok(saved)
  }

  pub fn delete(&self, id: &str) -> Result<(), String> {
    let mut inner = self.lock();
    let Some(old) = inner.macros.remove(id) else {
      return Err(format!(
        "There is no macro {id:?}. It may have been deleted."
      ));
    };
    if let Err(error) = persist(&inner) {
      inner.macros.insert(id.to_string(), old);
      return Err(error);
    }
    Ok(())
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
    self.inner.lock().unwrap_or_else(|e| e.into_inner())
  }
}

fn persist(inner: &Inner) -> Result<(), String> {
  match inner.path.as_ref() {
    Some(path) => atomic_json::write_json(path, &inner.macros)
      .map_err(|e| format!("The macros could not be saved: {e}")),
    None => Ok(()),
  }
}

/// A macro as an export file.
pub fn export(item: &Macro) -> Result<String, String> {
  serde_json::to_string_pretty(&ExportFile {
    emufleet_macro: EXPORT_VERSION,
    name: item.name.clone(),
    shortcut: item.shortcut.clone(),
    steps: item.steps.clone(),
  })
  .map_err(|e| e.to_string())
}

/// Read an export file into a draft for a new macro. The shortcut is not
/// kept: it may clash with one in this library.
pub fn import(text: &str) -> Result<Draft, String> {
  let file: ExportFile =
    serde_json::from_str(text).map_err(|e| format!("This is not an EmuFleet macro file: {e}"))?;
  if file.emufleet_macro > EXPORT_VERSION {
    return Err("This macro file is from a newer EmuFleet. Update the app.".to_string());
  }
  check_macro(&file.name, &file.steps)?;
  Ok(Draft {
    id: None,
    name: file.name,
    steps: file.steps,
    shortcut: None,
  })
}

/// The process-wide library, attached to the data folder on first use.
pub fn library() -> &'static Library {
  static LIBRARY: OnceLock<Library> = OnceLock::new();
  let library = LIBRARY.get_or_init(Library::default);
  #[cfg(not(test))]
  {
    static ATTACHED: std::sync::Once = std::sync::Once::new();
    ATTACHED.call_once(|| {
      if let Some(warning) = library.attach(crate::paths::config_dir().join(FILE_NAME)) {
        log::error!("{warning}");
      }
    });
  }
  library
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::macros::model::Action;

  fn draft(name: &str) -> Draft {
    Draft {
      id: None,
      name: name.to_string(),
      steps: vec![Step {
        delay_ms: 100,
        action: Action::Tap { x: 0.5, y: 0.5 },
      }],
      shortcut: None,
    }
  }

  #[test]
  fn a_saved_macro_survives_a_reload() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join(FILE_NAME);
    let first = Library::default();
    first.attach(path.clone());
    let saved = first.save(draft("Daily login"), "t1").expect("save");

    let second = Library::default();
    assert!(second.attach(path).is_none());
    assert_eq!(second.get(&saved.id), Some(saved.clone()));
    assert_eq!(second.find("Daily login").map(|m| m.id), Some(saved.id));
  }

  #[test]
  fn an_update_keeps_the_id_and_creation_time() {
    let library = Library::default();
    let saved = library.save(draft("A"), "t1").expect("save");
    let mut next = draft("B");
    next.id = Some(saved.id.clone());
    let updated = library.save(next, "t2").expect("update");
    assert_eq!(updated.id, saved.id);
    assert_eq!(updated.created_at, "t1");
    assert_eq!(updated.updated_at, "t2");
    assert_eq!(library.list().len(), 1);
  }

  #[test]
  fn a_shortcut_belongs_to_one_macro() {
    let library = Library::default();
    let mut a = draft("A");
    a.shortcut = Some("Ctrl+1".into());
    library.save(a, "t").expect("a");
    let mut b = draft("B");
    b.shortcut = Some("Ctrl+1".into());
    assert!(library.save(b, "t").unwrap_err().contains("already uses"));
  }

  #[test]
  fn export_and_import_round_trip() {
    let library = Library::default();
    let mut a = draft("Farm");
    a.shortcut = Some("Ctrl+2".into());
    let saved = library.save(a, "t").expect("save");
    let text = export(&saved).expect("export");
    let back = import(&text).expect("import");
    assert_eq!(back.name, "Farm");
    assert_eq!(back.steps, saved.steps);
    assert_eq!(back.shortcut, None);
    assert!(import("{}").is_err());
    assert!(import(&text.replace("\"emufleetMacro\": 1", "\"emufleetMacro\": 9")).is_err());
  }

  #[test]
  fn delete_removes_and_refuses_unknown_ids() {
    let library = Library::default();
    let saved = library.save(draft("A"), "t").expect("save");
    library.delete(&saved.id).expect("delete");
    assert!(library.delete(&saved.id).is_err());
  }
}
