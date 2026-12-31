//! The last common state of a folder and an emulator, and what is kept of the
//! states before it. With it a file that is missing on one side is known as
//! deleted there, not as new on the other.

use super::tree::{Entry, Tree};
use crate::store::atomic_json;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// How many earlier versions of one file are known.
const VERSIONS: usize = 4;
/// How many paths have earlier versions.
const PAST: usize = 20_000;

/// Size and time of a file. A change of either is a change of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stat {
  pub size: u64,
  pub time: i64,
}

/// One file that was the same on both sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Common {
  pub computer: Stat,
  pub android: Stat,
  /// Android's file was so new that one more write in the same second would
  /// not show. It is copied again a little later.
  #[serde(default)]
  pub again: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Record {
  /// The folder on the computer.
  pub path: String,
  /// See [`super::host::identity`].
  pub identity: String,
  /// The mark that Android had when this record was made. Another mark there
  /// means that Android went back to an earlier state, such as a snapshot.
  pub mark: String,
  /// The user said yes to a large first copy.
  pub agreed: bool,
  /// Paths that one side cannot store, and that the user knows about.
  pub told: BTreeSet<String>,
  pub files: BTreeMap<String, Common>,
  pub dirs: BTreeSet<String>,
  /// Versions that Android had before, by path. A snapshot brings them back.
  pub past: BTreeMap<String, Vec<Stat>>,
  /// The folder lost all its files, and the user has not said why.
  pub emptied: bool,
  /// The user said that the folder is empty on purpose.
  pub empty_on_purpose: bool,
  /// Deleted in Android, but this computer could not put them in its trash.
  pub staying: BTreeMap<String, Staying>,
}

/// A file that stays on the computer, although Android deleted it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Staying {
  pub name: String,
  pub version: Stat,
}

impl Record {
  pub fn new(path: String, identity: String) -> Self {
    Self {
      path,
      identity,
      ..Self::default()
    }
  }

  /// Both sides have this file now.
  pub fn keep(&mut self, key: &str, common: Common) {
    if let Some(before) = self.files.insert(key.to_string(), common)
      && before.android != common.android
    {
      self.remember(key, before.android);
    }
  }

  /// Neither side counts as known from now on: nothing is deleted, and nothing
  /// is replaced, until both were read again.
  pub fn distrust(&mut self) {
    self.mark.clear();
    self.identity.clear();
  }

  /// The folder lost all its files. From now on nothing counts as deleted on
  /// the computer, whatever comes into the folder next.
  pub fn doubt_empty(&mut self) {
    self.emptied = true;
    self.identity.clear();
  }

  /// The trash refused this version of a file.
  pub fn stay(&mut self, key: &str, name: &str, version: Stat) {
    self.files.remove(key);
    self.staying.insert(
      key.to_string(),
      Staying {
        name: name.to_string(),
        version,
      },
    );
  }

  pub fn stays(&self, key: &str, version: Stat) -> bool {
    self
      .staying
      .get(key)
      .is_some_and(|staying| staying.version == version)
  }

  /// Neither side has this file now.
  pub fn forget(&mut self, key: &str) {
    if let Some(before) = self.files.remove(key) {
      self.remember(key, before.android);
    }
  }

  /// One side does not know the last common state any more. What is not on
  /// both sides as it was then is no common state: the next round would take
  /// a file that could not be copied yet for one that was deleted.
  pub fn keep_proven(&mut self, computer: &Tree, android: &Tree) {
    let unproven: Vec<String> = self
      .files
      .iter()
      .filter(|(key, common)| {
        computer.files.get(*key).map(Entry::stat) != Some(common.computer)
          || android.files.get(*key).map(Entry::stat) != Some(common.android)
      })
      .map(|(key, _)| key.clone())
      .collect();
    for key in unproven {
      self.forget(&key);
    }
    self
      .dirs
      .retain(|key| computer.dirs.contains_key(key) && android.dirs.contains_key(key));
  }

  fn remember(&mut self, key: &str, version: Stat) {
    if self.past.len() >= PAST && !self.past.contains_key(key) {
      self.past.pop_first();
    }
    let versions = self.past.entry(key.to_string()).or_default();
    versions.retain(|known| *known != version);
    versions.push(version);
    if versions.len() > VERSIONS {
      versions.remove(0);
    }
  }

  /// Android had this very version in an earlier common state.
  pub fn had(&self, key: &str, version: Stat) -> bool {
    self
      .past
      .get(key)
      .is_some_and(|versions| versions.contains(&version))
  }

  pub fn load(file: &Path) -> Option<Self> {
    let (record, warning) = atomic_json::load_json(file, &atomic_json::now_stamp()).into_parts();
    if let Some(warning) = warning {
      log::warn!("the record of a folder {warning}");
    }
    record
  }

  /// Write the record. It does not wait for the disk: after a power cut an
  /// old or a lost record only means that nothing is deleted, and a wait can
  /// take as long as all other data on its way to the disk.
  pub fn save(&self, file: &Path) -> Result<(), String> {
    let write = || -> std::io::Result<()> {
      if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
      }
      let new = file.with_extension("new");
      std::fs::write(&new, serde_json::to_vec(self)?)?;
      std::fs::rename(&new, file)
    };
    write().map_err(|e| format!("The record of the folder could not be written: {e}"))
  }
}

/// The record of one emulator.
pub fn file_of(device_id: &str) -> PathBuf {
  crate::paths::config_dir()
    .join("folders")
    .join(format!("{device_id}.json"))
}

/// Remove a record, for an emulator that is deleted.
pub fn remove(file: &Path) {
  if let Err(e) = std::fs::remove_file(file)
    && e.kind() != std::io::ErrorKind::NotFound
  {
    log::warn!("a folder record could not be removed: {e}");
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn stat(size: u64, time: i64) -> Stat {
    Stat { size, time }
  }

  #[test]
  fn earlier_versions_are_known_and_limited() {
    let mut record = Record::default();
    for n in 0..8 {
      record.keep(
        "a",
        Common {
          computer: stat(n, 0),
          android: stat(n, 0),
          again: false,
        },
      );
    }
    assert!(!record.had("a", stat(7, 0)), "the present one is not past");
    assert!(record.had("a", stat(6, 0)));
    assert!(!record.had("a", stat(1, 0)));
    record.forget("a");
    assert!(record.had("a", stat(7, 0)));
  }

  #[test]
  fn a_record_survives_a_restart() {
    let dir = tempfile::tempdir().expect("dir");
    let file = dir.path().join("folders/one.json");
    let mut record = Record::new("/home/a/Photos".into(), "42".into());
    record.dirs.insert("sub".into());
    record.save(&file).expect("save");
    assert_eq!(Record::load(&file), Some(record));
    remove(&file);
    assert_eq!(Record::load(&file), None);
  }
}
