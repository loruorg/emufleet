//! The events of `src/types/egress.ts`. Before [`bind`] runs, which is the
//! case in tests, every emit is a no-op.

use super::model::CoreProgress;
use std::sync::OnceLock;
use tauri::{AppHandle, Emitter};

pub const EGRESS_CHANGED: &str = "egress-changed";
pub const EGRESS_CORE_PROGRESS: &str = "egress-core-progress";

static APP: OnceLock<AppHandle> = OnceLock::new();

/// Send events to `app` from now on.
pub fn bind(app: AppHandle) {
  let _ = APP.set(app);
}

fn emit<S: serde::Serialize + Clone>(event: &str, payload: S) {
  if let Some(app) = APP.get()
    && let Err(e) = app.emit(event, payload)
  {
    log::warn!("could not emit {event}: {e}");
  }
}

/// The library changed.
pub fn changed() {
  emit(EGRESS_CHANGED, ());
}

pub fn core_progress(progress: CoreProgress) {
  emit(EGRESS_CORE_PROGRESS, progress);
}
