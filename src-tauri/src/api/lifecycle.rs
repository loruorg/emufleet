//! Agent tools for a device's life: the boot wait, system images, snapshot
//! delete, wipe, clone and screen recording. Each one calls the command the
//! interface calls.

use super::app::{device, to_json};
use super::backend::{ApiError, Outcome};
use super::tools::{
  Effect, ParseError, Tool, args, device_id, invalid, object, require_absolute, require_text,
};
use crate::capture::record::{RecordingEngine, RecordingOptions};
use crate::commands;
use crate::device::DeviceStatus;
use crate::lifecycle::resume;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

/// The boot wait when the caller names none, in seconds.
pub const BOOT_WAIT_DEFAULT_SECS: u64 = 180;
/// The longest boot wait, in seconds.
pub const BOOT_WAIT_MAX_SECS: u64 = 600;
const BOOT_POLL: Duration = Duration::from_secs(1);

pub const NAMES: &[&str] = &[
  "wait_for_boot",
  "install_image",
  "delete_snapshot",
  "wipe_device",
  "clone_device",
  "start_recording",
  "stop_recording",
];

#[derive(Debug, Clone, PartialEq)]
pub enum LifecycleOp {
  WaitForBoot(BootArgs),
  InstallImage(ImageArgs),
  DeleteSnapshot(SnapshotArgs),
  Wipe(WipeArgs),
  Clone(CloneArgs),
  StartRecording(RecordArgs),
  StopRecording(StopArgs),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BootArgs {
  pub device_id: String,
  #[serde(default)]
  pub timeout_seconds: Option<u64>,
}

impl BootArgs {
  fn timeout(&self) -> Duration {
    Duration::from_secs(self.timeout_seconds.unwrap_or(BOOT_WAIT_DEFAULT_SECS))
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageArgs {
  /// An SDK package id, such as `system-images;android-35;google_apis;arm64-v8a`.
  pub package: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotArgs {
  pub device_id: String,
  pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WipeArgs {
  pub device_id: String,
  #[serde(default)]
  pub delete_snapshots: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloneArgs {
  pub device_id: String,
  #[serde(default)]
  pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordArgs {
  pub device_id: String,
  /// Stop by itself after this many seconds.
  #[serde(default)]
  pub duration_seconds: Option<u32>,
  /// Record with sound, through the emulator console.
  #[serde(default)]
  pub audio: bool,
  #[serde(default)]
  pub directory: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StopArgs {
  pub recording_id: String,
}

pub fn parse(name: &str, value: Value) -> Result<LifecycleOp, ParseError> {
  Ok(match name {
    "wait_for_boot" => {
      let a: BootArgs = args(name, value)?;
      if !(1..=BOOT_WAIT_MAX_SECS).contains(&a.timeout().as_secs()) {
        return Err(invalid(format!(
          "timeout_seconds must be from 1 to {BOOT_WAIT_MAX_SECS}."
        )));
      }
      LifecycleOp::WaitForBoot(a)
    }
    "install_image" => {
      let a: ImageArgs = args(name, value)?;
      if !a.package.starts_with("system-images;") {
        return Err(invalid(
          "package must be a system image id, such as system-images;android-35;google_apis;arm64-v8a.",
        ));
      }
      LifecycleOp::InstallImage(a)
    }
    "delete_snapshot" => {
      let a: SnapshotArgs = args(name, value)?;
      require_text("name", &a.name)?;
      LifecycleOp::DeleteSnapshot(a)
    }
    "wipe_device" => LifecycleOp::Wipe(args(name, value)?),
    "clone_device" => LifecycleOp::Clone(args(name, value)?),
    "start_recording" => {
      let a: RecordArgs = args(name, value)?;
      if let Some(dir) = &a.directory {
        require_absolute("directory", dir)?;
      }
      if a.duration_seconds == Some(0) {
        return Err(invalid("duration_seconds must be 1 or more."));
      }
      LifecycleOp::StartRecording(a)
    }
    "stop_recording" => {
      let a: StopArgs = args(name, value)?;
      require_text("recording_id", &a.recording_id)?;
      LifecycleOp::StopRecording(a)
    }
    other => return Err(ParseError::UnknownTool(other.to_string())),
  })
}

pub fn tools() -> Vec<Tool> {
  vec![
    Tool {
      name: "wait_for_boot",
      title: "Wait for boot",
      description: "Wait until a started device has finished its boot. Returns the device record when its status is \"running\", or fails when it stops, fails or the time runs out.",
      effect: Effect::ReadOnly,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "timeout_seconds": { "type": "integer", "minimum": 1, "maximum": BOOT_WAIT_MAX_SECS, "description": format!("Default {BOOT_WAIT_DEFAULT_SECS}. A computer with few cores needs more.") },
        }),
        &["device_id"],
      ),
    },
    Tool {
      name: "install_image",
      title: "Install system image",
      description: "Download and install an Android system image, so create_device can use it. Returns at once; the download takes minutes. Call list_images until the package is there.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: object(
        json!({
          "package": { "type": "string", "description": "SDK package id, such as system-images;android-35;google_apis;arm64-v8a." },
        }),
        &["package"],
      ),
    },
    Tool {
      name: "delete_snapshot",
      title: "Delete snapshot",
      description: "Delete one named snapshot of a device.",
      effect: Effect::Destructive,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "name": { "type": "string", "description": "Snapshot name from list_snapshots." },
        }),
        &["device_id", "name"],
      ),
    },
    Tool {
      name: "wipe_device",
      title: "Wipe device",
      description: "Erase a stopped device's data at its next start: apps, accounts and files. delete_snapshots also removes its named snapshots.",
      effect: Effect::Destructive,
      idempotent: true,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "delete_snapshots": { "type": "boolean" },
        }),
        &["device_id"],
      ),
    },
    Tool {
      name: "clone_device",
      title: "Clone device",
      description: "Make a new device that is a copy of a stopped device, data included.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "name": { "type": "string", "description": "Name of the copy. A name is made when empty." },
        }),
        &["device_id"],
      ),
    },
    Tool {
      name: "start_recording",
      title: "Start recording",
      description: "Record the screen to a video file on this computer. audio records sound too, through the emulator. Returns the recording with its id; call stop_recording with it.",
      effect: Effect::Write,
      idempotent: false,
      input_schema: object(
        json!({
          "device_id": device_id(),
          "duration_seconds": { "type": "integer", "minimum": 1 },
          "audio": { "type": "boolean" },
          "directory": { "type": "string", "description": "Absolute folder for the file. The captures folder when empty." },
        }),
        &["device_id"],
      ),
    },
    Tool {
      name: "stop_recording",
      title: "Stop recording",
      description: "Stop a recording and return it with the paths of its files.",
      effect: Effect::Write,
      idempotent: true,
      input_schema: object(
        json!({ "recording_id": { "type": "string", "description": "Id from start_recording." } }),
        &["recording_id"],
      ),
    },
  ]
}

pub async fn run(app: &AppHandle, op: LifecycleOp) -> Result<Outcome, ApiError> {
  match op {
    LifecycleOp::WaitForBoot(a) => wait_for_boot(app, &a).await,
    LifecycleOp::InstallImage(a) => {
      let sdk_path = crate::sdk::detect_sdk()
        .map(|path| path.to_string_lossy().to_string())
        .ok_or_else(|| {
          ApiError::unavailable("No Android SDK is installed yet. Open EmuFleet to set it up.")
        })?;
      let (handle, package) = (app.clone(), a.package.clone());
      tauri::async_runtime::spawn(async move {
        let devices = handle.state();
        if let Err(error) =
          commands::install_package_cmd(handle.clone(), devices, sdk_path, package.clone()).await
        {
          log::warn!("the API install of {package} failed: {error}");
        }
      });
      // The task above has not registered its install yet.
      let mut installing = commands::installs_in_flight_cmd();
      if !installing.contains(&a.package) {
        installing.push(a.package.clone());
      }
      to_json(json!({
        "package": a.package,
        "started": true,
        "installing": installing,
      }))
    }
    LifecycleOp::DeleteSnapshot(a) => {
      let id = device(app, &a.device_id)?.id;
      commands::delete_snapshot(id.clone(), a.name.clone(), app.state())
        .await
        .map_err(ApiError::from_command)?;
      to_json(json!({ "deleted": a.name, "device_id": id }))
    }
    LifecycleOp::Wipe(a) => {
      let id = device(app, &a.device_id)?.id;
      to_json(
        commands::wipe_device(id, a.delete_snapshots, app.state())
          .await
          .map_err(ApiError::from_command)?,
      )
    }
    LifecycleOp::Clone(a) => {
      let id = device(app, &a.device_id)?.id;
      to_json(
        commands::clone_device(
          app.clone(),
          commands::CloneArgs {
            device_id: id,
            display_name: a.name,
          },
          app.state(),
          app.state(),
          app.state(),
        )
        .await
        .map_err(ApiError::from_command)?,
      )
    }
    LifecycleOp::StartRecording(a) => {
      let id = device(app, &a.device_id)?.id;
      let options = RecordingOptions {
        engine: Some(if a.audio {
          RecordingEngine::Console
        } else {
          RecordingEngine::Adb
        }),
        duration_seconds: a.duration_seconds,
        directory: a.directory,
        ..RecordingOptions::default()
      };
      to_json(
        commands::start_recording(id, Some(options), app.state())
          .await
          .map_err(ApiError::from_command)?,
      )
    }
    LifecycleOp::StopRecording(a) => to_json(
      commands::stop_recording(a.recording_id, app.state())
        .await
        .map_err(ApiError::from_command)?,
    ),
  }
}

/// Poll the device record, which the watcher moves to running when the boot
/// is complete.
async fn wait_for_boot(app: &AppHandle, a: &BootArgs) -> Result<Outcome, ApiError> {
  let deadline = Instant::now() + a.timeout();
  let id = device(app, &a.device_id)?.id;
  loop {
    // Read before and after the record, so that a restart which begins or
    // ends in between is seen.
    let before = resume::starts_again(&id);
    let current = device(app, &id)?;
    let starts_again = before || resume::starts_again(&id);
    match current.status {
      DeviceStatus::Running => return to_json(current),
      DeviceStatus::Stopped | DeviceStatus::Stopping if starts_again => {}
      DeviceStatus::Stopped => {
        return Err(ApiError::conflict(format!(
          "{} is stopped. Call start_device first.",
          current.display_name
        )));
      }
      DeviceStatus::Error => {
        return Err(ApiError::failed(current.error_message.unwrap_or_else(
          || format!("{} failed to start.", current.display_name),
        )));
      }
      DeviceStatus::Stopping => {
        return Err(ApiError::conflict(format!(
          "{} is stopping. Call start_device when it is stopped.",
          current.display_name
        )));
      }
      // A slow boot is not a failure: the device becomes running when its
      // checks pass.
      DeviceStatus::Booting | DeviceStatus::NotResponding => {}
    }
    if Instant::now() >= deadline {
      return Err(ApiError::new(
        504,
        "timeout",
        format!(
          "{} did not finish its boot in {} seconds.",
          current.display_name,
          a.timeout().as_secs()
        ),
      ));
    }
    tokio::time::sleep(BOOT_POLL).await;
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_name_has_a_tool() {
    let names: Vec<&str> = tools().iter().map(|tool| tool.name).collect();
    assert_eq!(names, NAMES);
  }

  #[test]
  fn arguments_are_checked() {
    assert!(
      parse(
        "wait_for_boot",
        json!({"device_id": "d", "timeout_seconds": 0})
      )
      .is_err()
    );
    assert!(
      parse(
        "wait_for_boot",
        json!({"device_id": "d", "timeout_seconds": 601})
      )
      .is_err()
    );
    assert!(parse("install_image", json!({"package": "platform-tools"})).is_err());
    assert!(
      parse(
        "install_image",
        json!({"package": "system-images;android-35;google_apis;arm64-v8a"})
      )
      .is_ok()
    );
    assert!(
      parse(
        "start_recording",
        json!({"device_id": "d", "directory": "videos"})
      )
      .is_err()
    );
    assert!(
      parse(
        "start_recording",
        json!({"device_id": "d", "duration_seconds": 0})
      )
      .is_err()
    );
    assert!(parse("delete_snapshot", json!({"device_id": "d", "name": ""})).is_err());
  }
}
