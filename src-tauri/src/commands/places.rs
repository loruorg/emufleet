//! Saved places: named positions for every device.
//!
//! The list is [`crate::widgets::geo::places::PlaceStore`], managed state
//! made at start. Applying a place is `set_location` with its position, so
//! there is no command for it here.

use crate::widgets::geo::places::{Place, PlaceStore};
use crate::widgets::geo::{Coordinate, GeoError};
use serde::Deserialize;
use tauri::State;

/// What [`save_place`] takes.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavePlaceRequest {
  pub name: String,
  pub latitude: f64,
  pub longitude: f64,
  #[serde(default)]
  pub altitude: Option<f64>,
}

/// Every saved place, oldest first.
#[tauri::command]
pub async fn list_places(places: State<'_, PlaceStore>) -> Result<Vec<Place>, GeoError> {
  Ok(places.list())
}

/// Save a position under a name. Returns the new list.
#[tauri::command]
pub async fn save_place(
  request: SavePlaceRequest,
  places: State<'_, PlaceStore>,
) -> Result<Vec<Place>, GeoError> {
  places.save(
    &request.name,
    Coordinate {
      latitude: request.latitude,
      longitude: request.longitude,
      altitude: request.altitude,
    },
  )
}

/// Delete a saved place. Returns the new list.
#[tauri::command]
pub async fn delete_place(
  id: String,
  places: State<'_, PlaceStore>,
) -> Result<Vec<Place>, GeoError> {
  places.delete(&id)
}

#[cfg(test)]
mod tests {
  #[test]
  fn a_save_request_deserialises_from_the_camel_case_the_frontend_sends() {
    let request: super::SavePlaceRequest =
      serde_json::from_str(r#"{"name":"Office","latitude":51.5,"longitude":-0.12}"#)
        .expect("deserialize");
    assert_eq!(request.name, "Office");
    assert_eq!(request.altitude, None);
  }
}
