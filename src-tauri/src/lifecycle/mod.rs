//! Start, stop, restart and quit, once for every path that does them.
//!
//! Three paths start an emulator (the Start button, a batch, a fan-out) and
//! five stop one (the Stop button, a batch, a fan-out stop, quit, and the
//! API). Each path used to do its own version: a batch start dropped nothing
//! but registered a ghost instance, a batch stop skipped the teardown, a
//! fan-out instance got no device settings and no network flags. Now every
//! path calls [`launch::launch`] and [`stop::stop`], so a device starts and
//! stops the same way whoever asks.
//!
//! - [`preflight`] checks disk, memory, the adb server and the AVD locks
//!   before a start, and says what is wrong.
//! - [`launch`] builds the full set of launch flags and starts the emulator.
//! - [`resume`] starts a device from its saved state, and without it when the
//!   state is broken or the guest does not wake up.
//! - [`stop`] finishes recordings, stops what the device owns, and lets the
//!   emulator save before it exits.
//! - [`restart`] reboots the guest and keeps the device record, streams and
//!   route.
//! - [`quit`] leaves the devices running when the app quits, or stops them
//!   when the user asks.

pub mod launch;
pub mod preflight;
pub mod quit;
pub mod restart;
pub mod resume;
pub mod stop;

use crate::device::DeviceStore;
use crate::devsettings::SettingsStore;
use crate::emulator::EmulatorStore;
use tauri::AppHandle;

/// The stores a start or a stop works on, and the window to tell.
#[derive(Clone, Copy)]
pub struct Fleet<'a> {
  /// `None` in tests, where there is no window.
  pub app: Option<&'a AppHandle>,
  pub devices: &'a DeviceStore,
  pub emulator: &'a EmulatorStore,
  pub settings: &'a SettingsStore,
}

impl<'a> Fleet<'a> {
  /// The managed stores of a running app.
  pub fn of(app: &'a AppHandle) -> Option<Self> {
    use tauri::Manager;
    Some(Self {
      app: Some(app),
      devices: app.try_state::<DeviceStore>()?.inner(),
      emulator: app.try_state::<EmulatorStore>()?.inner(),
      settings: app.try_state::<SettingsStore>()?.inner(),
    })
  }

  /// Push a device's recorded state to the UI.
  pub fn announce(&self, device_id: &str) {
    if let Some(app) = self.app {
      crate::runtime::watcher::emit_recorded_status(app, device_id);
    }
  }
}
