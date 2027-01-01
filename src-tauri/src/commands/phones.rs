//! Phones. The work is in [`crate::phones`] and in `compat/phone.rs`, and
//! `src/types/phones.ts` is the contract.

use crate::compat::engine;
use crate::phones::catalog::{Card, Model, Variant};
use crate::phones::countries::{Choice, Country};
use crate::phones::model::{Failure, MovementAction, Phone, Route, Track};
use crate::phones::store::Wanted;
use crate::phones::values::Object;

#[tauri::command]
pub async fn phones() -> Result<Vec<Phone>, Failure> {
  engine().all_phones().await
}

#[tauri::command]
pub async fn phone_models() -> Vec<Card> {
  Model::cards()
}

#[tauri::command]
pub async fn phone_countries() -> Vec<Choice> {
  Country::choices()
}

#[tauri::command]
pub async fn phone_create(
  model_id: String,
  name: Option<String>,
  variant: Option<Variant>,
  country: Option<String>,
) -> Result<Phone, Failure> {
  let wanted = Wanted {
    model: model_id,
    name,
    variant,
    country,
  };
  engine().create_phone(wanted).await
}

#[tauri::command]
pub async fn phone_rename(id: String, name: String) -> Result<Phone, Failure> {
  engine().rename_phone(&id, &name).await
}

#[tauri::command]
pub async fn phone_change(id: String, device: Object) -> Result<Phone, Failure> {
  engine().change_phone(&id, device).await
}

#[tauri::command]
pub async fn phone_reset(id: String) -> Result<Phone, Failure> {
  engine().reset_phone(&id).await
}

#[tauri::command]
pub async fn phone_set_country(
  id: String,
  country: String,
  operator: Option<String>,
  keeps_place: bool,
) -> Result<Phone, Failure> {
  engine()
    .set_phone_country(&id, &country, operator, keeps_place)
    .await
}

/// Apps see another phone after that.
#[tauri::command]
pub async fn phone_new_identifiers(id: String) -> Result<Phone, Failure> {
  engine().renew_phone(&id).await
}

#[tauri::command]
pub async fn phone_duplicate(id: String, with_apps: bool) -> Result<Phone, Failure> {
  engine().duplicate_phone(&id, with_apps).await
}

/// Remove a phone with its apps and their data.
#[tauri::command]
pub async fn phone_remove(id: String) -> Result<(), Failure> {
  engine().remove_phone(&id).await
}

#[tauri::command]
pub async fn phone_set_route(id: String, route: Route, follows: bool) -> Result<Phone, Failure> {
  engine().set_phone_route(&id, route, follows).await
}

#[tauri::command]
pub async fn phone_follow_route(id: String) -> Result<Phone, Failure> {
  engine().follow_route(&id).await
}

#[tauri::command]
pub async fn phone_move(
  id: String,
  track: Track,
  speed: f64,
  repeat: bool,
) -> Result<Phone, Failure> {
  engine().move_phone(&id, track, speed, repeat).await
}

#[tauri::command]
pub async fn phone_movement(
  id: String,
  action: MovementAction,
  speed: Option<f64>,
) -> Result<Phone, Failure> {
  engine().control_movement(&id, action, speed).await
}

/// The line on a map: latitude and longitude.
#[tauri::command]
pub async fn phone_track(id: String) -> Vec<[f64; 2]> {
  engine().track_of(&id)
}
