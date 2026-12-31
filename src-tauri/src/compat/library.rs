//! The library: which apps there are, and what each one is set to.
//!
//! One JSON file, written atomically with one backup. A package holds its
//! copies, so an entry without files cannot be written down. A file that
//! cannot be read is kept aside ([`atomic_json::load_json`]) and reported.
//!
//! What a person asks for is on the disk before they hear that it worked.
//! What an app does, such as a start or a crash, counts at once and is
//! written a moment later ([`Library::note`]): a busy disk must not hold an
//! app back. A write never blocks a reader.

use super::model::{Failure, Options};
use crate::store::atomic_json;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub const FILE_NAME: &str = "library.json";
/// The longest name a person can give.
pub const MAX_NAME_CHARS: usize = 80;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Contents {
  packages: Vec<Package>,
}

/// One app and all its entries. They share the files and the version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Package {
  pub package: String,
  /// The app's own name.
  pub label: String,
  pub version: String,
  pub version_code: i64,
  /// File names in the folder of the version. The base is first.
  pub files: Vec<String>,
  pub copies: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
  /// Also the name of its data folder.
  pub id: String,
  /// The name a person gave. `None` shows the app's own.
  #[serde(default)]
  pub name: Option<String>,
  pub added_at: i64,
  #[serde(default)]
  pub last_opened_at: Option<i64>,
  #[serde(default)]
  pub options: Options,
  #[serde(default)]
  pub failure: Option<Failure>,
}

impl Entry {
  pub fn new(id: String, options: Options) -> Self {
    Self {
      id,
      name: None,
      added_at: now(),
      last_opened_at: None,
      options,
      failure: None,
    }
  }
}

/// An entry together with the package it belongs to.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
  /// The package, with all its entries.
  pub package: Package,
  pub entry: Entry,
}

impl Found {
  pub fn name(&self) -> &str {
    self.entry.name.as_deref().unwrap_or(&self.package.label)
  }
}

/// Milliseconds since 1970.
pub fn now() -> i64 {
  chrono::Utc::now().timestamp_millis()
}

#[derive(Debug)]
pub struct Library {
  path: PathBuf,
  contents: Mutex<Contents>,
  /// Held during a write, so writes come one after the other.
  writing: Mutex<()>,
  /// Something in `contents` is not on the disk yet.
  dirty: AtomicBool,
  warning: Option<String>,
  /// The file was there and could be read.
  is_whole: bool,
}

impl Library {
  pub fn open(folder: &Path) -> Arc<Self> {
    let path = folder.join(FILE_NAME);
    let (contents, warning) =
      atomic_json::load_json::<Contents>(&path, &atomic_json::now_stamp()).into_parts();
    let warning = warning.map(|text| format!("The list of apps {text}"));
    if let Some(warning) = &warning {
      log::error!("{warning}");
    }
    Arc::new(Self {
      path,
      is_whole: contents.is_some() && warning.is_none(),
      contents: Mutex::new(contents.unwrap_or_default()),
      writing: Mutex::default(),
      dirty: AtomicBool::new(false),
      warning,
    })
  }

  /// The ids of all entries. `None` when the file was not there or damaged:
  /// then an id that is not here can still have data.
  pub fn ids(&self) -> Option<HashSet<String>> {
    let contents = self.lock();
    let entries = contents.packages.iter().flat_map(|package| &package.copies);
    self
      .is_whole
      .then(|| entries.map(|entry| entry.id.clone()).collect())
  }

  /// What was wrong with the file when it was read.
  pub fn warning(&self) -> Option<&str> {
    self.warning.as_deref()
  }

  fn lock(&self) -> MutexGuard<'_, Contents> {
    self.contents.lock().unwrap_or_else(PoisonError::into_inner)
  }

  /// Every entry, the oldest first.
  pub fn list(&self) -> Vec<Found> {
    let mut all: Vec<Found> = self.lock().packages.iter().flat_map(with_entries).collect();
    all.sort_by(|a, b| (a.entry.added_at, &a.entry.id).cmp(&(b.entry.added_at, &b.entry.id)));
    all
  }

  pub fn find(&self, id: &str) -> Result<Found, Failure> {
    self
      .lock()
      .packages
      .iter()
      .find_map(|package| {
        let entry = package.copies.iter().find(|entry| entry.id == id)?;
        Some(Found {
          package: package.clone(),
          entry: entry.clone(),
        })
      })
      .ok_or_else(Failure::unknown_app)
  }

  pub fn package(&self, name: &str) -> Option<Package> {
    let contents = self.lock();
    contents
      .packages
      .iter()
      .find(|p| p.package == name)
      .cloned()
  }

  pub fn packages(&self) -> Vec<Package> {
    self.lock().packages.clone()
  }

  /// Change the contents and write them. Nothing changes when the change or
  /// the write fails. `change` runs twice: for the file, and then for the
  /// memory, which can have news of [`Library::note`] by then.
  fn update<R>(&self, change: impl Fn(&mut Contents) -> Result<R, Failure>) -> Result<R, Failure> {
    let _one_write = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
    let before = self.lock().clone();
    let mut next = before.clone();
    let result = change(&mut next)?;
    if next != before {
      self.write(&next)?;
      change(&mut self.lock())?;
    }
    Ok(result)
  }

  fn write(&self, contents: &Contents) -> Result<(), Failure> {
    let json = serde_json::to_vec_pretty(contents)
      .map_err(|error| Failure::other(format!("Could not save the list of apps: {error}")))?;
    atomic_json::write_bytes(&self.path, &json)
      .map_err(|error| Failure::io("save the list of apps", &self.path, &error))
  }

  /// Change an entry at once and write it a moment later.
  pub fn note(self: &Arc<Self>, id: &str, change: impl FnOnce(&mut Entry)) {
    {
      let mut contents = self.lock();
      let mut entries = contents.packages.iter_mut().flat_map(|p| &mut p.copies);
      let Some(entry) = entries.find(|entry| entry.id == id) else {
        return;
      };
      change(entry);
    }
    self.write_soon();
  }

  fn write_soon(self: &Arc<Self>) {
    // One write takes everything that has changed until it begins.
    if !self.dirty.swap(true, Ordering::SeqCst) {
      let library = self.clone();
      tauri::async_runtime::spawn_blocking(move || library.flush());
    }
  }

  /// Write what is not on the disk yet.
  pub fn flush(&self) {
    let _one_write = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
    if !self.dirty.swap(false, Ordering::SeqCst) {
      return;
    }
    let contents = self.lock().clone();
    if let Err(failure) = self.write(&contents) {
      log::warn!("{failure} {}", failure.detail.clone().unwrap_or_default());
    }
  }

  /// Put a package in, or replace the version of a known one. Its entries stay.
  pub fn put(&self, package: Package) -> Result<(), Failure> {
    self.update(|contents| {
      let package = package.clone();
      match contents
        .packages
        .iter_mut()
        .find(|known| known.package == package.package)
      {
        Some(known) => {
          let copies = std::mem::take(&mut known.copies);
          *known = Package { copies, ..package };
        }
        None => contents.packages.push(package),
      }
      Ok(())
    })
  }

  /// Add an entry with the options of `id`, and a name that tells them apart.
  pub fn duplicate(&self, id: &str, new_id: String) -> Result<Found, Failure> {
    let blank = Entry::new(new_id, Options::default());
    self.update(|contents| {
      let package = contents
        .packages
        .iter_mut()
        .find(|package| package.copies.iter().any(|entry| entry.id == id))
        .ok_or_else(Failure::unknown_app)?;
      let options = package
        .copies
        .iter()
        .find(|entry| entry.id == id)
        .map(|entry| entry.options.clone())
        .unwrap_or_default();
      let taken: Vec<&str> = package
        .copies
        .iter()
        .map(|entry| entry.name.as_deref().unwrap_or(&package.label))
        .collect();
      let name = (2..)
        .map(|number| format!("{} {number}", package.label))
        .find(|name| !taken.contains(&name.as_str()));
      let entry = Entry {
        name,
        options,
        ..blank.clone()
      };
      package.copies.push(entry.clone());
      Ok(Found {
        package: package.clone(),
        entry,
      })
    })
  }

  pub fn edit(&self, id: &str, change: impl Fn(&mut Entry)) -> Result<Found, Failure> {
    self.update(|contents| {
      let package = contents
        .packages
        .iter_mut()
        .find(|package| package.copies.iter().any(|entry| entry.id == id))
        .ok_or_else(Failure::unknown_app)?;
      let entry = package
        .copies
        .iter_mut()
        .find(|entry| entry.id == id)
        .ok_or_else(Failure::unknown_app)?;
      change(entry);
      let entry = entry.clone();
      Ok(Found {
        package: package.clone(),
        entry,
      })
    })
  }

  /// Give an entry a name. An empty one brings the app's own name back.
  pub fn rename(&self, id: &str, name: &str) -> Result<Found, Failure> {
    let name: String = name.trim().chars().take(MAX_NAME_CHARS).collect();
    self.edit(id, |entry| {
      entry.name = (!name.is_empty()).then(|| name.clone());
    })
  }

  /// Drop an entry. The package goes with its last one.
  pub fn remove(&self, id: &str) -> Result<(), Failure> {
    self.update(|contents| {
      for package in &mut contents.packages {
        package.copies.retain(|entry| entry.id != id);
      }
      contents
        .packages
        .retain(|package| !package.copies.is_empty());
      Ok(())
    })
  }

  /// Clear each failure that `is_over` accepts. Answers the changed entries.
  pub fn clear_failures(self: &Arc<Self>, is_over: impl Fn(&Failure) -> bool) -> Vec<String> {
    let mut changed = Vec::new();
    for entry in self.lock().packages.iter_mut().flat_map(|p| &mut p.copies) {
      if entry.failure.as_ref().is_some_and(&is_over) {
        entry.failure = None;
        changed.push(entry.id.clone());
      }
    }
    if !changed.is_empty() {
      self.write_soon();
    }
    changed
  }
}

fn with_entries(package: &Package) -> Vec<Found> {
  package
    .copies
    .iter()
    .map(|entry| Found {
      package: package.clone(),
      entry: entry.clone(),
    })
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::compat::model::{FailureKind, Theme};

  fn package(name: &str, code: i64, ids: &[&str]) -> Package {
    Package {
      package: name.into(),
      label: "Notes".into(),
      version: format!("{code}.0"),
      version_code: code,
      files: vec!["base.apk".into()],
      copies: ids
        .iter()
        .enumerate()
        .map(|(index, id)| Entry {
          added_at: index as i64,
          ..Entry::new((*id).into(), Options::default())
        })
        .collect(),
    }
  }

  #[test]
  fn entries_survive_a_restart_and_an_update_of_the_app() {
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    library.put(package("org.a", 1, &["x"])).expect("put");
    library
      .edit("x", |entry| entry.options.theme = Theme::Dark)
      .expect("edit");
    let second = library.duplicate("x", "y".into()).expect("duplicate");
    assert_eq!(second.name(), "Notes 2");
    assert_eq!(second.entry.options.theme, Theme::Dark);
    assert_eq!(
      library.duplicate("y", "z".into()).expect("third").name(),
      "Notes 3"
    );
    library.put(package("org.a", 2, &[])).expect("update");

    let again = Library::open(folder.path());
    assert_eq!(library.ids(), None);
    assert_eq!(again.ids().map(|ids| ids.len()), Some(3));
    assert_eq!(again.warning(), None);
    let ids: Vec<_> = again.list().into_iter().map(|f| f.entry.id).collect();
    assert_eq!(ids, ["x", "y", "z"]);
    let found = again.find("x").expect("x");
    assert_eq!(found.package.version_code, 2);
    assert_eq!(found.entry.options.theme, Theme::Dark);
  }

  #[test]
  fn a_package_goes_with_its_last_entry() {
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    library.put(package("org.a", 1, &["x", "y"])).expect("put");
    library.remove("x").expect("remove");
    assert!(library.package("org.a").is_some());
    library.remove("y").expect("remove");
    assert_eq!(library.package("org.a"), None);
    assert_eq!(
      library.find("y").expect_err("gone").kind,
      FailureKind::NotFound
    );
  }

  #[test]
  fn an_empty_name_brings_the_own_name_back() {
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    library.put(package("org.a", 1, &["x"])).expect("put");
    assert_eq!(library.rename("x", "  Work ").expect("name").name(), "Work");
    assert_eq!(library.rename("x", " ").expect("reset").name(), "Notes");
    let long = "é".repeat(200);
    let name = library.rename("x", &long).expect("long");
    assert_eq!(name.name().chars().count(), MAX_NAME_CHARS);
  }

  #[test]
  fn a_damaged_file_is_kept_and_reported() {
    let folder = tempfile::tempdir().expect("folder");
    let path = folder.path().join(FILE_NAME);
    std::fs::write(&path, "{ broken").expect("write");
    let library = Library::open(folder.path());
    assert!(
      library
        .warning()
        .is_some_and(|text| text.contains("corrupt"))
    );
    assert_eq!(library.ids(), None);
    library.put(package("org.a", 1, &["x"])).expect("put");
    let kept = std::fs::read_dir(folder.path())
      .expect("list")
      .flatten()
      .find(|entry| entry.file_name().to_string_lossy().contains("corrupt"))
      .expect("the damaged file is still there");
    assert_eq!(
      std::fs::read_to_string(kept.path()).expect("read"),
      "{ broken"
    );
  }

  #[test]
  fn a_write_that_fails_changes_nothing() {
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    library.put(package("org.a", 1, &["x"])).expect("put");
    // A folder in place of the file: the rename onto it cannot work.
    std::fs::remove_file(folder.path().join(FILE_NAME)).expect("remove");
    std::fs::create_dir_all(folder.path().join(FILE_NAME).join("in")).expect("block");
    assert!(library.remove("x").is_err());
    assert!(library.find("x").is_ok());
  }

  #[test]
  fn only_failures_that_are_over_are_cleared() {
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    library.put(package("org.a", 1, &["x", "y"])).expect("put");
    let fail =
      |id: &str, kind| library.note(id, |entry| entry.failure = Some(Failure::new(kind, "no")));
    fail("x", FailureKind::SetupNeeded);
    fail("y", FailureKind::Crashed);
    let changed = library.clear_failures(|failure| failure.kind == FailureKind::SetupNeeded);
    assert_eq!(changed, ["x"]);
    assert!(library.find("y").expect("y").entry.failure.is_some());
  }

  #[test]
  fn a_note_counts_at_once_and_reaches_the_disk() {
    let folder = tempfile::tempdir().expect("folder");
    let library = Library::open(folder.path());
    library.put(package("org.a", 1, &["x"])).expect("put");
    library.note("x", |entry| entry.last_opened_at = Some(5));
    library.note("gone", |entry| entry.last_opened_at = Some(6));
    let opened = |library: &Library| library.find("x").expect("x").entry.last_opened_at;
    assert_eq!(opened(&library), Some(5));
    // A change that is written meanwhile does not lose it.
    library.rename("x", "Work").expect("rename");
    assert_eq!(opened(&library), Some(5));
    library.flush();
    assert_eq!(opened(&Library::open(folder.path())), Some(5));
  }
}
