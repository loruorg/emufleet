//! What one side has: its files and folders, by [`names::key`].

use super::names;
use std::collections::BTreeMap;

/// One file. `time` is in the side's own unit: nanoseconds on the computer,
/// seconds in Android.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
  /// The path as this side writes it.
  pub rel: String,
  pub size: u64,
  pub time: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tree {
  pub files: BTreeMap<String, Entry>,
  pub dirs: BTreeMap<String, String>,
  /// Keys of parts that could not be read, so nothing is known about them.
  pub closed: Vec<String>,
  /// Paths that the other side cannot store.
  pub refused: Vec<String>,
}

impl Tree {
  /// Add a file. When its name differs from another one only in case, the
  /// first one stays and this one is refused.
  pub fn add_file(&mut self, entry: Entry) {
    let key = names::key(&entry.rel);
    if self.files.contains_key(&key) || self.dirs.contains_key(&key) {
      self.refused.push(entry.rel);
    } else {
      self.files.insert(key, entry);
    }
  }

  pub fn add_dir(&mut self, rel: String) {
    let key = names::key(&rel);
    if self.files.contains_key(&key) {
      self.refused.push(rel);
    } else {
      // Two folders whose names differ only in case are one in Android.
      self.dirs.entry(key).or_insert(rel);
    }
  }

  /// The other side cannot have this file or folder, whatever it has there
  /// under the same key.
  pub fn refuse(&mut self, rel: String) {
    self.closed.push(names::key(&rel));
    self.refused.push(rel);
  }

  pub fn close(&mut self, rel: &str) {
    self.closed.push(names::key(rel));
  }

  pub fn is_closed(&self, key: &str) -> bool {
    self.closed.iter().any(|closed| {
      key
        .strip_prefix(closed.as_str())
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
  }
}
