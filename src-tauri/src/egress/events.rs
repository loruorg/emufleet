//! The three events of `src/types/egress.ts`, and the app handle the route
//! work that runs on its own needs. Before [`bind`] runs, which is the case
//! in tests, every emit is a no-op and the fleet is empty.

use super::model::{CoreProgress, DeviceRoute};
use crate::device::{Device, DeviceStore};
use std::sync::OnceLock;
use tauri::{AppHandle, Emitter, Manager};

pub const EGRESS_CHANGED: &str = "egress-changed";
pub const EGRESS_DEVICE: &str = "egress-device";
pub const EGRESS_CORE_PROGRESS: &str = "egress-core-progress";

static APP: OnceLock<AppHandle> = OnceLock::new();

/// Send events to `app` from now on, forward every gateway state change,
/// and start the route timer.
pub fn bind(app: AppHandle) {
  let _ = APP.set(app);
  super::runtime().set_listener(std::sync::Arc::new(|route| device(&route)));
  super::watch::start();
}

/// Every device record, for the route timer and the background checks.
pub fn fleet() -> Vec<Device> {
  APP
    .get()
    .and_then(|app| app.try_state::<DeviceStore>())
    .map(|store| store.list())
    .unwrap_or_default()
}

fn emit<S: serde::Serialize + Clone>(event: &str, payload: S) {
  if let Some(app) = APP.get()
    && let Err(e) = app.emit(event, payload)
  {
    log::warn!("could not emit {event}: {e}");
  }
}

/// The library or an assignment changed.
pub fn changed() {
  emit(EGRESS_CHANGED, ());
}

pub fn device(route: &DeviceRoute) {
  emit(EGRESS_DEVICE, route.clone());
}

pub fn core_progress(progress: CoreProgress) {
  emit(EGRESS_CORE_PROGRESS, progress);
}
