//! Eco mode and the live view frame rate limit. The work is in
//! [`crate::eco`].

use crate::device::DeviceStore;
use crate::eco::watch::DeviceLevel;
use crate::eco::{self, EcoSettings};
use tauri::State;

/// The eco settings.
#[tauri::command]
pub fn eco_settings() -> EcoSettings {
  eco::settings()
}

/// Turn eco mode on or off. Devices come back to normal priority at the next
/// tick when it goes off.
#[tauri::command]
pub fn set_eco_mode(on: bool) -> Result<EcoSettings, String> {
  eco::update(|settings| settings.eco_mode = on)
}

/// Limit a device's live view frame rate, or take the limit off with `None`.
/// Running streams change at the next tick.
#[tauri::command]
pub fn set_device_fps_limit(
  id: String,
  fps: Option<f64>,
  devices: State<'_, DeviceStore>,
) -> Result<EcoSettings, String> {
  devices.get(&id).ok_or("Device not found")?;
  eco::validate_limit(fps)?;
  eco::update(|settings| match fps {
    Some(fps) => {
      settings.fps_limits.insert(id, fps);
    }
    None => {
      settings.fps_limits.remove(&id);
    }
  })
}

/// The level each running device has now: normal, or background.
#[tauri::command]
pub fn eco_levels() -> Vec<DeviceLevel> {
  eco::watch::levels()
}
