//! One ordered input queue for each running device.
//!
//! Two faults lived here before. Each tap, key and line of text resolved its
//! device again, and that resolution runs `adb emu avd name` to prove the
//! console port still belongs to the device: one process for every tap. And
//! nothing put the calls in order: text went through the console and keys
//! through adb, so Enter could arrive before the text it was meant to send.
//!
//! A [`Driver`] fixes both. It holds the proof for one running instance of a
//! device, keyed by its instance id, console port and boot start, so a
//! restart proves it again and a tap does not. And its [`Driver::turn`] is a
//! fair async lock: gestures run one at a time, in the order they asked.

use super::frames;
use super::input::{Injector, Placement};
use super::rotation::{self, Rotation};
use super::{Geometry, StreamError};
use crate::adb::Adb;
use crate::adb::serial;
use crate::avd::edit::settings_from_ini;
use crate::avd::ini::IniFile;
use crate::console::ConsoleTarget;
use crate::device::Device;
use crate::grpc::link::Link;
use crate::sdk;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

/// What makes one run of a device different from the next.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Instance {
  instance_id: String,
  port: u16,
  boot_started_at: Option<String>,
}

impl Instance {
  fn of(device: &Device) -> Self {
    Self {
      instance_id: device.instance_id.clone(),
      port: device.port,
      boot_started_at: device.boot_started_at.clone(),
    }
  }
}

/// The input path to one running instance of a device.
pub struct Driver {
  instance: Instance,
  injector: Injector,
  turn: tokio::sync::Mutex<Turn>,
}

/// What a gesture may learn and keep for the next one.
#[derive(Debug, Default)]
pub struct Turn {
  /// The display rotation, and the screen size it was read at.
  rotation: Option<(Geometry, Rotation)>,
}

/// One gesture's hold on its device. Dropping it lets the next one run.
pub struct Lane<'a> {
  driver: &'a Driver,
  turn: tokio::sync::MutexGuard<'a, Turn>,
}

impl Driver {
  pub fn injector(&self) -> &Injector {
    &self.injector
  }

  /// Wait for this device's turn. `tokio`'s mutex is fair, so gestures run
  /// in the order they asked for it.
  pub async fn turn(&self) -> Lane<'_> {
    Lane {
      driver: self,
      turn: self.turn.lock().await,
    }
  }
}

impl Lane<'_> {
  pub fn injector(&self) -> &Injector {
    &self.driver.injector
  }

  /// Where console points go on a screen of this size.
  ///
  /// A frame from gRPC carries its turn, kept in the geometry cache. Else the
  /// rotation is read one time for each screen size. When it cannot be read,
  /// the placement has none and gestures take the adb path.
  pub async fn placement(&mut self, screen: Geometry) -> Placement {
    let injector = &self.driver.injector;
    // A gRPC frame says its own turn from the panel.
    if let Some(rotation) =
      frames::geometry_cache().turn(injector.device_id(), screen, frames::GEOMETRY_MAX_AGE)
    {
      return Placement {
        screen,
        rotation: Some(rotation),
      };
    }
    if let Some((size, rotation)) = self.turn.rotation
      && size == screen
    {
      return Placement {
        screen,
        rotation: Some(rotation),
      };
    }
    match rotation::read_rotation(injector.device_id(), injector.adb(), injector.serial()).await {
      Ok(rotation) => {
        self.turn.rotation = Some((screen, rotation));
        Placement {
          screen,
          rotation: Some(rotation),
        }
      }
      Err(error) => {
        log::warn!("{error}");
        Placement {
          screen,
          rotation: None,
        }
      }
    }
  }
}

/// Every device that has a driver.
#[derive(Default)]
pub struct Drivers {
  map: Mutex<HashMap<String, Arc<Driver>>>,
}

impl Drivers {
  /// The driver for a running device, proved to be that device one time for
  /// each instance.
  ///
  /// `config_ini` is the AVD's `config.ini`, read for `hw.keyboard`.
  pub async fn for_device(
    &self,
    device: &Device,
    config_ini: &Path,
  ) -> Result<Arc<Driver>, StreamError> {
    if !device.status.is_active() || device.port == 0 {
      return Err(StreamError::NotRunning {
        device: device.display_name.clone(),
      });
    }
    let instance = Instance::of(device);
    if let Some(driver) = self
      .lock()
      .get(&device.id)
      .filter(|driver| driver.instance == instance)
    {
      return Ok(Arc::clone(driver));
    }

    let sdk_path = sdk::detect_sdk().ok_or_else(|| {
      StreamError::rejected("No Android SDK was detected, so adb cannot be run. Run setup first.")
    })?;
    let adb = Adb::for_sdk(&sdk_path);
    let serial = serial::resolve_device(&adb, device).await?;
    let console = ConsoleTarget {
      instance_id: device.instance_id.clone(),
      port: device.port,
      adb_path: Some(sdk::get_adb_path(&sdk_path)),
    };
    let driver = Arc::new(Driver {
      instance,
      injector: Injector::new(
        device.id.clone(),
        adb,
        serial,
        console,
        has_keyboard(config_ini),
        Link::new(device.port, device.avd_name.clone()),
      ),
      turn: tokio::sync::Mutex::new(Turn::default()),
    });
    self.lock().insert(device.id.clone(), Arc::clone(&driver));
    Ok(driver)
  }

  /// Drop a device's proof, so the next gesture proves it again. Called when
  /// the console at its port no longer answers as that device.
  pub fn forget(&self, device_id: &str) {
    self.lock().remove(device_id);
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Driver>>> {
    self.map.lock().unwrap_or_else(|e| e.into_inner())
  }
}

/// The process-wide driver registry.
pub fn drivers() -> &'static Drivers {
  static DRIVERS: OnceLock<Drivers> = OnceLock::new();
  DRIVERS.get_or_init(Drivers::default)
}

/// Whether the AVD has a hardware keyboard. An AVD that cannot be read counts
/// as one without, which sends text the slower way that always types.
fn has_keyboard(config_ini: &Path) -> bool {
  IniFile::load(config_ini)
    .map(|ini| settings_from_ini(&ini).keyboard)
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::device::DeviceStatus;

  fn device(port: u16, boot: &str) -> Device {
    Device {
      id: "dev-1".to_string(),
      display_name: "My Pixel".to_string(),
      avd_name: "emufleet_a".to_string(),
      instance_id: "inst-1".to_string(),
      status: DeviceStatus::Running,
      port,
      boot_started_at: Some(boot.to_string()),
      ..Device::default()
    }
  }

  /// A restart changes the boot start, and a new console port changes the
  /// port: either one means a new instance that must be proved again.
  #[test]
  fn a_restart_or_a_new_port_is_a_new_instance() {
    let first = Instance::of(&device(5554, "2026-11-15T10:00:00Z"));
    assert_eq!(first, Instance::of(&device(5554, "2026-11-15T10:00:00Z")));
    assert_ne!(first, Instance::of(&device(5556, "2026-11-15T10:00:00Z")));
    assert_ne!(first, Instance::of(&device(5554, "2026-11-15T11:00:00Z")));
  }

  #[tokio::test]
  async fn a_stopped_device_has_no_driver() {
    let mut stopped = device(0, "x");
    stopped.status = DeviceStatus::Stopped;
    let error = match drivers()
      .for_device(&stopped, Path::new("/nonexistent/config.ini"))
      .await
    {
      Err(error) => error,
      Ok(_) => panic!("a stopped device must be refused"),
    };
    assert!(matches!(error, StreamError::NotRunning { .. }), "{error:?}");
  }

  #[test]
  fn the_keyboard_flag_comes_from_the_avd() {
    let dir = tempfile::tempdir().expect("temp dir");
    let config = dir.path().join("config.ini");
    std::fs::write(&config, "hw.keyboard=yes\n").expect("write");
    assert!(has_keyboard(&config));
    std::fs::write(&config, "hw.keyboard = no\n").expect("write");
    assert!(!has_keyboard(&config));
    assert!(!has_keyboard(&dir.path().join("missing.ini")));
  }
}
