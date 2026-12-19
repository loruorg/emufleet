//! The capture command surface: screenshots and screen recording.
//!
//! All of the real work is in [`crate::capture`], which knows nothing about
//! Tauri. This module resolves a device id to a target that has been **proved**
//! to still be that device, calls the capture layer, and hands back a
//! serialisable result.
//!
//! # Every command is `async`
//!
//! A `#[tauri::command] pub fn` compiles to `ExecutionContext::Blocking` and
//! runs inline on the thread that dispatches IPC. A screenshot is half a second
//! and a recording is minutes; either one there freezes the window. Every
//! command below is an `async fn`, and every process wait inside them is
//! enforced on a blocking worker by [`crate::adb::capture_async`].
//!
//! # Every command re-checks who it is talking to
//!
//! A console port is a lease that the pool re-issues the moment a device stops,
//! so a record read a second ago can already name a different emulator. For a
//! capture that is not a small problem: a screenshot taken through a stale port
//! is **a picture of somebody else's screen**, handed to the user under their
//! own device's name, and nothing in the image would give it away. So
//! [`crate::capture::resolve`] asks the console at that port which AVD it is
//! running before anything is captured, exactly as the destructive `adb`
//! commands do.
//!
//! # Errors carry a kind
//!
//! Every command returns [`CaptureError`], not a `String`, so the UI can tell
//! "that port belongs to another emulator now" from "the device did not answer"
//! and offer the right next step for each. The message is always a full
//! sentence naming what was attempted, on which device, and what the tool said.

use crate::capture::history::{self, CaptureEntry};
use crate::capture::record::{Recording, RecordingOptions};
use crate::capture::screenshot::{FleetScreenshot, Screenshot, ScreenshotOptions};
use crate::capture::{
  CaptureError, CaptureErrorKind, CaptureSettings, record, resolve, screenshot, settings,
};
use crate::device::DeviceStore;
use tauri::State;

/// Photograph one device.
///
/// `adb exec-out screencap -p` by default, whose bytes are validated against
/// the PNG signature **and** the `IEND` trailer as they arrive. That check is
/// not belt and braces: `exec-out` loses the remote exit code and folds the
/// device's stderr into the payload, and it was measured doing exactly that —
/// `screencap -p -d 999999` returned exit 0 and 84 bytes reading
/// `Failed to take take screenshot…` where the image should have been.
///
/// `options.inline` returns the image as a `data:image/png;base64,…` URL, ready
/// for an `<img src>`; `options.save` writes it to a folder under a timestamped
/// name that never overwrites an existing file.
#[tauri::command]
pub async fn take_screenshot(
  id: String,
  options: Option<ScreenshotOptions>,
  devices: State<'_, DeviceStore>,
) -> Result<Screenshot, CaptureError> {
  let target = resolve(&id, &devices).await?;
  let options = options.unwrap_or_else(ScreenshotOptions::saved_and_shown);
  let shot = screenshot::take(&target, &options).await?;
  history::remember_screenshot(&shot);
  Ok(shot)
}

/// Photograph the whole fleet at once.
///
/// `ids` names a subset; omit it for every running device. Each device is
/// captured on its own task, so twenty phones land inside one second rather
/// than the ten a sequential pass would take at the measured 0.16–0.53 s each.
///
/// **One device's failure never removes another's picture from the set.** A
/// wedged device comes back in `failures` with its own sentence, beside the
/// nineteen images that did arrive. That is the whole point of capturing a
/// fleet as one action.
///
/// Images are written to disk and returned as paths, never inline: twenty
/// screenshots as base64 would be tens of megabytes inside a single IPC reply.
#[tauri::command]
pub async fn take_fleet_screenshot(
  ids: Option<Vec<String>>,
  options: Option<ScreenshotOptions>,
  devices: State<'_, DeviceStore>,
) -> Result<FleetScreenshot, CaptureError> {
  let options = options.unwrap_or_default();
  let set = screenshot::fleet(&devices, ids.as_deref(), &options).await?;
  for shot in &set.shots {
    history::remember_screenshot(shot);
  }
  Ok(set)
}

/// Start recording a device's screen.
///
/// Returns as soon as the recording is under way; the file lands when it
/// finishes or when [`stop_recording`] is called. Poll [`recording_status`] for
/// progress.
///
/// The 180-second limit is **read from the device, not assumed**. On Android 16
/// here, `screenrecord v1.4`'s own help says `Set to 0 to remove the time
/// limit`, and `--time-limit 200` and `--time-limit 0` were both accepted — so a
/// ten-minute recording is one file. On a build whose help says
/// `Default / maximum is 180`, or on a device that cannot be asked, the
/// recording is split into 180-second segments and `plan.chained` says so, with
/// `plan.reason` naming why. Chaining is not free: a segment boundary costs two
/// to three seconds of dead time, measured, while the encoder restarts.
///
/// Leave `durationSeconds` empty to record until stopped.
#[tauri::command]
pub async fn start_recording(
  id: String,
  options: Option<RecordingOptions>,
  devices: State<'_, DeviceStore>,
) -> Result<Recording, CaptureError> {
  let target = resolve(&id, &devices).await?;
  record::start(target, options.unwrap_or_default()).await
}

/// Stop a recording and wait for its file.
///
/// The stop is sent to the **device-side** `screenrecord` as `SIGINT`, found by
/// `pgrep -f` on this recording's own path. That is what makes the MP4
/// readable: an MP4 is only playable once its `moov` atom has been written, and
/// killing the host-side `adb` client instead is a race — it truncated a
/// five-second recording to 4.04 s in testing, and once produced a file
/// `ffprobe` could not read a duration from at all. `pgrep -f <path>` rather
/// than `pkill screenrecord` because two recordings can run on one device at
/// once, measured, and a name-wide kill would stop the other one too.
#[tauri::command]
pub async fn stop_recording(
  recording_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<Recording, CaptureError> {
  // The device is resolved from the recording rather than from the caller, so a
  // stop can never be aimed at the wrong emulator. A device that has since
  // disappeared is not an error: the recording still has to be closed out, and
  // the supervisor's own deadline will finish it.
  let snapshot = record::registry()
    .get_snapshot(&recording_id)
    .ok_or_else(|| {
      CaptureError::new(
        CaptureErrorKind::NotFound,
        format!(
          "There is no recording with the id {recording_id:?}. It may have already finished."
        ),
      )
    })?;
  let target = resolve(&snapshot.device_id, &devices).await.ok();
  record::stop(&recording_id, target.as_ref()).await
}

/// Every recording this session knows about, live ones first.
#[tauri::command]
pub async fn recording_status() -> Result<Vec<Recording>, CaptureError> {
  Ok(record::status())
}

/// Every saved capture whose files still exist, newest first. Kept across
/// restarts.
#[tauri::command]
pub async fn capture_history() -> Result<Vec<CaptureEntry>, CaptureError> {
  Ok(
    tauri::async_runtime::spawn_blocking(history::list)
      .await
      .unwrap_or_default(),
  )
}

/// The largest picture a preview reads. A real screenshot is under 2 MB.
const MAX_PREVIEW_BYTES: u64 = 32 * 1024 * 1024;

/// The full picture of a saved screenshot, as a `data:` URL, for a preview.
/// Only a file in the capture list is read.
#[tauri::command]
pub async fn read_capture(path: String) -> Result<String, CaptureError> {
  tauri::async_runtime::spawn_blocking(move || {
    if !history::knows_screenshot(&path) {
      return Err(CaptureError::rejected(
        "That file is not a screenshot in the capture list.".to_string(),
      ));
    }
    let file = std::path::Path::new(&path);
    let size = std::fs::metadata(file).map(|meta| meta.len()).unwrap_or(0);
    if size > MAX_PREVIEW_BYTES {
      return Err(CaptureError::rejected(format!(
        "{path} is larger than a screenshot can be."
      )));
    }
    let bytes = std::fs::read(file)
      .map_err(|e| CaptureError::io("this computer", "read the screenshot", file, &e))?;
    if !screenshot::is_complete_png(&bytes) {
      return Err(CaptureError::rejected(format!(
        "{path} is not a whole PNG."
      )));
    }
    Ok(crate::capture::png_data_url(&bytes))
  })
  .await
  .map_err(|_| CaptureError::rejected("The preview was cancelled.".to_string()))?
}

/// The defaults, folders and engine facts the capture UI needs, in one call.
///
/// The engine facts are measured properties (which container, which side the
/// file lands on, whether there is audio, whether two can run at once), so the
/// UI enables and disables its controls from the backend's knowledge instead of
/// duplicating it in TypeScript.
#[tauri::command]
pub async fn capture_settings() -> Result<CaptureSettings, CaptureError> {
  Ok(settings())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::capture::screenshot::ScreenshotSource;

  /// A `#[tauri::command] pub fn` runs inline on the IPC thread, so a wedged
  /// capture would freeze the window. Only an `async fn` satisfies this bound;
  /// making any of these synchronous again stops the crate compiling.
  #[test]
  fn every_capture_command_is_async() {
    fn assert_async_0<F: std::future::Future>(_: fn() -> F) {}
    fn assert_async_2<A, B, F: std::future::Future>(_: fn(A, B) -> F) {}
    fn assert_async_3<A, B, C, F: std::future::Future>(_: fn(A, B, C) -> F) {}

    assert_async_3(take_screenshot);
    assert_async_3(take_fleet_screenshot);
    assert_async_3(start_recording);
    assert_async_2(stop_recording);
    assert_async_0(recording_status);
    assert_async_0(capture_history);
    fn assert_async_1<A, F: std::future::Future>(_: fn(A) -> F) {}
    assert_async_1(read_capture);
    assert_async_0(capture_settings);
  }

  /// Every optional argument the frontend can leave out has to survive being
  /// absent, and land on the behaviour the docs promise.
  #[test]
  fn optional_arguments_all_have_a_default() {
    assert_eq!(
      serde_json::from_str::<Option<ScreenshotOptions>>("null").expect("parse"),
      None
    );
    assert_eq!(
      serde_json::from_str::<Option<RecordingOptions>>("null").expect("parse"),
      None
    );
    // The single-device default both saves and shows; the fleet default only
    // saves, because inlining twenty images is tens of megabytes of JSON.
    let single = ScreenshotOptions::saved_and_shown();
    assert!(single.save && single.inline);
    let fleet = ScreenshotOptions::default();
    assert!(!fleet.inline);
    assert_eq!(RecordingOptions::default().engine, None);
  }

  /// The frontend sends camelCase; these are the spellings that must not drift.
  #[test]
  fn the_enum_spellings_the_frontend_sends_are_accepted() {
    assert_eq!(
      serde_json::from_str::<ScreenshotSource>("\"adb\"").expect("parse"),
      ScreenshotSource::Adb
    );
    assert_eq!(
      serde_json::from_str::<ScreenshotSource>("\"console\"").expect("parse"),
      ScreenshotSource::Console
    );
    assert_eq!(
      serde_json::from_str::<record::RecordingEngine>("\"adb\"").expect("parse"),
      record::RecordingEngine::Adb
    );
    assert_eq!(
      serde_json::from_str::<record::RecordingEngine>("\"console\"").expect("parse"),
      record::RecordingEngine::Console
    );
  }

  /// The error the UI branches on has to keep its kind across the IPC boundary.
  #[test]
  fn an_error_reaches_the_frontend_with_its_kind_intact() {
    let json = serde_json::to_value(CaptureError::new(
      CaptureErrorKind::WrongDevice,
      "emulator-5554 is now running emufleet_b, not emufleet_a.",
    ))
    .expect("serialize");
    assert_eq!(json["kind"], "wrongDevice");
    assert!(
      json["message"]
        .as_str()
        .expect("message")
        .contains("emufleet_b")
    );
  }

  #[test]
  fn the_settings_command_answers_without_a_device() {
    let settings = tauri::async_runtime::block_on(capture_settings()).expect("settings");
    assert_eq!(settings.screenshot_extension, "png");
    assert_eq!(settings.engines.len(), 2);
  }

  #[test]
  fn the_status_command_answers_with_a_list_rather_than_failing_when_empty() {
    let list = tauri::async_runtime::block_on(recording_status()).expect("status");
    // A fresh session may legitimately have none; the contract is that it is a
    // list either way.
    assert!(list.iter().all(|recording| !recording.id.is_empty()));
  }
}
