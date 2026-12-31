//! What the engine needs from the rest of EmuFleet: a window to tell, and
//! the emulators. Tests have their own.

use super::model::{App, Failure, FailureKind, Setup};
use crate::adb::install::InstallOptions;
use crate::commands;
use crate::device::{DeviceStatus, DeviceStore};
use futures_util::future::BoxFuture;
use std::path::PathBuf;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

pub const SETUP_EVENT: &str = "compat-setup";
pub const APP_EVENT: &str = "compat-app";
pub const REMOVED_EVENT: &str = "compat-app-removed";

/// A device that is starting gets this long. Its own deadline is shorter.
const BOOT_LIMIT: Duration = Duration::from_secs(240);
const BOOT_LOOK_EVERY: Duration = Duration::from_millis(500);

/// Something that the interface shows has changed.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
  Setup(Setup),
  App(Box<App>),
  Removed(String),
}

/// An app to run on an emulator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnDevice {
  pub device_id: String,
  pub package: String,
  pub version_code: i64,
  pub files: Vec<PathBuf>,
}

pub type Done<'a> = BoxFuture<'a, Result<(), Failure>>;

pub trait Host: Send + Sync {
  fn tell(&self, change: Change);
  /// Install the app on a device, starting it when it is off, and open it.
  fn open_on_device(&self, app: OnDevice) -> Done<'_>;
}

impl Host for AppHandle {
  fn tell(&self, change: Change) {
    let sent = match change {
      Change::Setup(setup) => self.emit(SETUP_EVENT, setup),
      Change::App(app) => self.emit(APP_EVENT, app),
      Change::Removed(id) => self.emit(REMOVED_EVENT, id),
    };
    if let Err(error) = sent {
      log::warn!("could not tell the windows about an app: {error}");
    }
  }

  fn open_on_device(&self, app: OnDevice) -> Done<'_> {
    Box::pin(open_on_device(self, app))
  }
}

async fn open_on_device(handle: &AppHandle, app: OnDevice) -> Result<(), Failure> {
  let id = app.device_id;
  boot(handle, &id).await?;
  let known = commands::adb_package_info(id.clone(), app.package.clone(), handle.state()).await;
  let has_it = known
    .is_ok_and(|info| info.installed && info.version_code == u64::try_from(app.version_code).ok());
  if !has_it {
    let mut files = app
      .files
      .iter()
      .map(|file| file.to_string_lossy().into_owned());
    let base = files
      .next()
      .ok_or_else(|| Failure::not_found("The files of this app are gone. Add the app again."))?;
    let options = InstallOptions {
      reinstall: true,
      allow_test: true,
      ..InstallOptions::default()
    };
    let installed = commands::install_apk(
      handle.clone(),
      id.clone(),
      base,
      Some(options),
      Some(files.collect()),
      handle.state(),
    )
    .await
    .map_err(|error| Failure::other("The emulator did not take the app.").detail(error))?;
    if !installed.success {
      let diagnosis = installed.diagnosis;
      let failure = match diagnosis.code.as_deref() {
        Some("INSTALL_FAILED_INSUFFICIENT_STORAGE") => {
          Failure::new(FailureKind::DiskSpace, diagnosis.summary)
        }
        _ => Failure::other(diagnosis.summary),
      };
      return Err(failure.detail(diagnosis.raw));
    }
  }
  let launched = commands::launch_package(id, app.package, None, None, handle.state())
    .await
    .map_err(|error| Failure::other("The emulator did not open the app.").detail(error))?;
  if !launched.outcome.started {
    return Err(Failure::other(launched.message));
  }
  Ok(())
}

/// Have the device running.
async fn boot(handle: &AppHandle, id: &str) -> Result<(), Failure> {
  let status = || {
    handle
      .state::<DeviceStore>()
      .get(id)
      .map(|device| (device.status, device.error_message))
      .ok_or_else(|| {
        Failure::not_found("The emulator for this app is not there any more. Choose another one.")
      })
  };
  let refused = |error: String| Failure::other("The emulator did not start.").detail(error);
  if matches!(status()?.0, DeviceStatus::Stopped | DeviceStatus::Error) {
    commands::start_device(
      handle.clone(),
      id.to_string(),
      false,
      handle.state(),
      handle.state(),
      handle.state(),
    )
    .await
    .map_err(refused)?;
  }
  let running = async {
    loop {
      match status()? {
        (DeviceStatus::Running, _) => return Ok(()),
        (DeviceStatus::Error | DeviceStatus::Stopped, error) => {
          return Err(refused(error.unwrap_or_default()));
        }
        _ => tokio::time::sleep(BOOT_LOOK_EVERY).await,
      }
    }
  };
  tokio::time::timeout(BOOT_LIMIT, running)
    .await
    .unwrap_or_else(|_| Err(Failure::other("The emulator took too long to start.")))
}
