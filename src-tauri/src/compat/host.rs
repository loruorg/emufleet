//! What the engine needs from the rest of EmuFleet: a window to tell, and
//! the emulators. Tests have their own.

use super::model::{App, Failure, FailureKind, Problem, Setup};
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
pub const PROBLEM_EVENT: &str = "compat-problem";

/// A device that is starting gets this long. Its own deadline is shorter.
const BOOT_LIMIT: Duration = Duration::from_secs(240);
const BOOT_LOOK_EVERY: Duration = Duration::from_millis(500);

/// Something that the interface shows has changed.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
  Setup(Setup),
  App(Box<App>),
  Removed(String),
  Problem(Problem),
}

/// An app to run on an emulator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnDevice {
  pub device_id: String,
  pub package: String,
  pub files: Vec<PathBuf>,
  /// When the device got exactly these files, by its own clock.
  pub installed_at: Option<String>,
}

/// Answers when the device got the files that it has now.
pub type Done<'a> = BoxFuture<'a, Result<Option<String>, Failure>>;

pub trait Host: Send + Sync {
  fn tell(&self, change: Change);
  /// Install the app on a device, starting it when it is off, and open it.
  fn open_on_device(&self, app: OnDevice) -> Done<'_>;
  /// The permission to bring the window of another program to the front.
  /// Only a Wayland compositor asks for one, and it gives it to the window
  /// that a person has just used.
  fn activation_token(&self) -> BoxFuture<'_, Option<String>> {
    Box::pin(async { None })
  }
}

impl Host for AppHandle {
  fn tell(&self, change: Change) {
    let sent = match change {
      Change::Setup(setup) => self.emit(SETUP_EVENT, setup),
      Change::App(app) => self.emit(APP_EVENT, app),
      Change::Removed(id) => self.emit(REMOVED_EVENT, id),
      Change::Problem(problem) => self.emit(PROBLEM_EVENT, problem),
    };
    if let Err(error) = sent {
      log::warn!("could not tell the windows about an app: {error}");
    }
  }

  fn open_on_device(&self, app: OnDevice) -> Done<'_> {
    Box::pin(open_on_device(self, app))
  }

  #[cfg(target_os = "linux")]
  fn activation_token(&self) -> BoxFuture<'_, Option<String>> {
    Box::pin(wayland::activation_token(self))
  }
}

#[cfg(target_os = "linux")]
mod wayland {
  use gtk::gdk::Display;
  use gtk::gio::prelude::AppLaunchContextExt;
  use gtk::gio::{AppInfo, AppInfoCreateFlags};
  use gtk::prelude::ObjectExt;
  use std::time::Duration;
  use tauri::AppHandle;

  const LIMIT: Duration = Duration::from_secs(1);

  /// GTK asks the compositor, and only on its own thread.
  pub async fn activation_token(app: &AppHandle) -> Option<String> {
    let (sender, token) = tokio::sync::oneshot::channel();
    app
      .run_on_main_thread(move || {
        let _ = sender.send(ask());
      })
      .ok()?;
    let token = tokio::time::timeout(LIMIT, token).await.ok()?.ok()?;
    if token.is_none() {
      log::info!("the compositor gave no permission to bring a window to the front");
    }
    token
  }

  fn ask() -> Option<String> {
    let display = Display::default()?;
    if display.type_().name() != "GdkWaylandDisplay" {
      return None;
    }
    let program = AppInfo::create_from_commandline("bareapk", None, AppInfoCreateFlags::NONE);
    let context = display.app_launch_context()?;
    let token = context.startup_notify_id(Some(&program.ok()?), &[])?;
    Some(token.to_string())
  }
}

/// When the device got the app that it has. `None` without one.
async fn installed_at(handle: &AppHandle, id: &str, package: &str) -> Option<String> {
  let info = commands::adb_package_info(id.to_string(), package.to_string(), handle.state());
  let info = info.await.ok()?;
  info.last_update_time.filter(|_| info.installed)
}

async fn open_on_device(handle: &AppHandle, app: OnDevice) -> Result<Option<String>, Failure> {
  let id = app.device_id;
  boot(handle, &id).await?;
  // Two builds can have one version code, and a snapshot can bring an old
  // build back. The time says which one the device has.
  let mut now = installed_at(handle, &id, &app.package).await;
  if now.is_none() || now != app.installed_at {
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
    now = installed_at(handle, &id, &app.package).await;
  }
  let launched = commands::launch_package(id, app.package, None, None, handle.state())
    .await
    .map_err(|error| Failure::other("The emulator did not open the app.").detail(error))?;
  if !launched.outcome.started {
    return Err(Failure::other(launched.message));
  }
  Ok(now)
}

/// Have the device running.
async fn boot(handle: &AppHandle, id: &str) -> Result<(), Failure> {
  let status = || {
    handle
      .state::<DeviceStore>()
      .get(id)
      .map(|device| (device.status, device.error_message))
      .ok_or_else(|| {
        Failure::new(
          FailureKind::DeviceMissing,
          "The emulator for this app is not there any more. Choose another one.",
        )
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
