//! Saved places: named positions the user keeps. They are for every device,
//! not for one.
//!
//! Stored in `saved-places.json` in the data root through [`atomic_json`], so
//! a crash during a write cannot leave half a file. A file that cannot be
//! read is moved aside and the list starts empty; the log says where the old
//! file went.
//!
//! A place is applied with `set_location`, like a position typed by hand, so
//! nothing here talks to a device.

use super::{Coordinate, GeoError, GeoErrorKind};
use crate::store::atomic_json;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

/// The file name in the data root.
const FILE_NAME: &str = "saved-places.json";

/// Most places the list holds.
pub const MAX_PLACES: usize = 200;

/// Longest place name, in characters.
pub const MAX_NAME_CHARS: usize = 60;

/// One saved place.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
  pub id: String,
  pub name: String,
  pub latitude: f64,
  pub longitude: f64,
  /// Metres, when the pin had one.
  #[serde(default)]
  pub altitude: Option<f64>,
}

/// The saved places, oldest first, and the file that holds them.
#[derive(Debug)]
pub struct PlaceStore {
  places: Mutex<Vec<Place>>,
  path: PathBuf,
}

impl PlaceStore {
  /// The store in `dir`.
  pub fn new(dir: PathBuf) -> Self {
    let path = dir.join(FILE_NAME);
    let (loaded, warning) =
      atomic_json::load_json::<Vec<Place>>(&path, &atomic_json::now_stamp()).into_parts();
    if let Some(warning) = warning {
      log::error!("{FILE_NAME} {warning}");
    }
    Self {
      places: Mutex::new(loaded.unwrap_or_default()),
      path,
    }
  }

  /// Every saved place, oldest first.
  pub fn list(&self) -> Vec<Place> {
    self.lock().clone()
  }

  /// Save a position under a name. Returns the new list.
  ///
  /// The write happens while the lock is held, so the file and the list can
  /// never disagree. A write that fails leaves both as they were.
  pub fn save(&self, name: &str, at: Coordinate) -> Result<Vec<Place>, GeoError> {
    let name = place_name(name)?;
    at.validate()?;
    let mut places = self.lock();
    if places.len() >= MAX_PLACES {
      return Err(GeoError::new(
        GeoErrorKind::InvalidOptions,
        format!("there are {MAX_PLACES} saved places, which is the limit; delete one first"),
      ));
    }
    places.push(Place {
      id: uuid::Uuid::new_v4().to_string(),
      name,
      latitude: at.latitude,
      longitude: at.longitude,
      altitude: at.altitude,
    });
    if let Err(error) = self.write(&places) {
      places.pop();
      return Err(error);
    }
    Ok(places.clone())
  }

  /// Delete a place. A place that is not in the list is already deleted, so
  /// that is not an error. Returns the new list.
  pub fn delete(&self, id: &str) -> Result<Vec<Place>, GeoError> {
    let mut places = self.lock();
    let Some(index) = places.iter().position(|place| place.id == id) else {
      return Ok(places.clone());
    };
    let removed = places.remove(index);
    if let Err(error) = self.write(&places) {
      places.insert(index, removed);
      return Err(error);
    }
    Ok(places.clone())
  }

  fn lock(&self) -> MutexGuard<'_, Vec<Place>> {
    self.places.lock().unwrap_or_else(|e| e.into_inner())
  }

  fn write(&self, places: &[Place]) -> Result<(), GeoError> {
    atomic_json::write_json(&self.path, &places).map_err(|e| {
      GeoError::new(
        GeoErrorKind::Storage,
        format!("could not write the saved places: {e}"),
      )
    })
  }
}

/// A place name, trimmed, or the reason it cannot be one.
fn place_name(raw: &str) -> Result<String, GeoError> {
  let name = raw.trim();
  let refuse = |message: String| Err(GeoError::new(GeoErrorKind::InvalidOptions, message));
  if name.is_empty() {
    return refuse("a saved place needs a name".to_string());
  }
  if name.chars().count() > MAX_NAME_CHARS {
    return refuse(format!(
      "a place name can have at most {MAX_NAME_CHARS} characters"
    ));
  }
  if name.chars().any(char::is_control) {
    return refuse("a place name cannot contain line breaks or tabs".to_string());
  }
  Ok(name.to_string())
}

#[cfg(test)]
mod tests {
  use super::*;

  fn london() -> Coordinate {
    Coordinate {
      latitude: 51.5072,
      longitude: -0.1276,
      altitude: Some(11.0),
    }
  }

  #[test]
  fn a_saved_place_is_listed_and_is_there_after_a_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = PlaceStore::new(dir.path().to_path_buf());
    assert!(store.list().is_empty());
    let places = store.save("  Office  ", london()).expect("save");
    assert_eq!(places.len(), 1);
    assert_eq!(places[0].name, "Office", "the name is trimmed");
    assert_eq!(places[0].altitude, Some(11.0));

    let reopened = PlaceStore::new(dir.path().to_path_buf());
    assert_eq!(reopened.list(), places);
  }

  #[test]
  fn places_keep_the_order_they_were_saved_in() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = PlaceStore::new(dir.path().to_path_buf());
    store.save("First", london()).expect("save");
    let places = store.save("Second", london()).expect("save");
    let names: Vec<&str> = places.iter().map(|place| place.name.as_str()).collect();
    assert_eq!(names, ["First", "Second"]);
    assert_ne!(places[0].id, places[1].id);
  }

  #[test]
  fn a_deleted_place_is_gone_after_a_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = PlaceStore::new(dir.path().to_path_buf());
    let places = store.save("Office", london()).expect("save");
    store.save("Home", london()).expect("save");
    let left = store.delete(&places[0].id).expect("delete");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].name, "Home");
    // Twice is not an error.
    assert_eq!(store.delete(&places[0].id).expect("delete again"), left);
    assert_eq!(PlaceStore::new(dir.path().to_path_buf()).list(), left);
  }

  #[test]
  fn a_bad_name_or_position_is_refused_and_nothing_is_saved() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = PlaceStore::new(dir.path().to_path_buf());
    for name in ["", "   ", "line\nbreak", &"x".repeat(MAX_NAME_CHARS + 1)] {
      let error = store.save(name, london()).expect_err("bad name");
      assert_eq!(error.kind, GeoErrorKind::InvalidOptions, "{name:?}");
    }
    let error = store
      .save("Nowhere", Coordinate::new(91.0, 0.0))
      .expect_err("bad latitude");
    assert_eq!(error.kind, GeoErrorKind::InvalidCoordinate);
    assert!(store.list().is_empty());
    assert!(store.save(&"x".repeat(MAX_NAME_CHARS), london()).is_ok());
  }

  #[test]
  fn the_list_has_a_limit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = PlaceStore::new(dir.path().to_path_buf());
    *store.lock() = (0..MAX_PLACES)
      .map(|index| Place {
        id: index.to_string(),
        name: format!("Place {index}"),
        latitude: 0.0,
        longitude: 0.0,
        altitude: None,
      })
      .collect();
    let error = store.save("One more", london()).expect_err("full");
    assert!(error.message.contains("delete one"), "{}", error.message);
  }

  /// A write that fails leaves the list as it was, so the screen and the file
  /// agree.
  #[test]
  fn a_failed_write_changes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = PlaceStore::new(dir.path().to_path_buf());
    let saved = store.save("Office", london()).expect("save");
    // A folder where the file is: the rename at the end of the write fails.
    std::fs::remove_file(dir.path().join(FILE_NAME)).expect("remove");
    std::fs::create_dir(dir.path().join(FILE_NAME)).expect("block");
    let error = store.save("Home", london()).expect_err("blocked");
    assert_eq!(error.kind, GeoErrorKind::Storage);
    assert_eq!(store.list(), saved);
    let error = store.delete(&saved[0].id).expect_err("blocked");
    assert_eq!(error.kind, GeoErrorKind::Storage);
    assert_eq!(store.list(), saved);
  }

  #[test]
  fn a_file_that_cannot_be_read_is_kept_aside_and_the_list_starts_empty() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join(FILE_NAME), b"{ not json").expect("write");
    let store = PlaceStore::new(dir.path().to_path_buf());
    assert!(store.list().is_empty());
    let kept = std::fs::read_dir(dir.path())
      .expect("list")
      .filter_map(Result::ok)
      .any(|entry| entry.file_name().to_string_lossy().contains("corrupt"));
    assert!(kept, "the unreadable file is kept for the user");
  }

  #[test]
  fn a_place_serialises_with_the_names_the_frontend_reads() {
    let json = serde_json::to_string(&Place {
      id: "a".to_string(),
      name: "Office".to_string(),
      latitude: 1.0,
      longitude: 2.0,
      altitude: None,
    })
    .expect("serialize");
    assert_eq!(
      json,
      r#"{"id":"a","name":"Office","latitude":1.0,"longitude":2.0,"altitude":null}"#
    );
  }
}
