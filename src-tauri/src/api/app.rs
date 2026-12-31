//! The real [`Backend`]: each operation calls the Tauri command the UI calls.
//!
//! A command that takes `State<'_, T>` gets `app.state::<T>()`, which is the
//! same value Tauri would inject. The operations not routed through a command
//! are the shell and the logcat tail, which call the `adb` layer the
//! `adb_shell` command calls, with a caller-chosen deadline, and route import
//! and assignment, which call [`crate::egress::service`] directly.

use super::backend::{ApiError, Backend, Outcome};
use super::tools::{
  self, AddProxyArgs, AssignArgs, CreateArgs, ImportArgs, InstallArgs, LocationArgs, LogcatArgs,
  Op, ProfilesArgs, ScreenshotArgs, ShellArgs, SnapshotArgs,
};
use crate::adb::shell::{self, Quoting};
use crate::adb::{Adb, AdbError, serial};
use crate::capture::screenshot::ScreenshotOptions;
use crate::commands;
use crate::device::{Device, DeviceStatus, DeviceStore};
use crate::{catalog, sdk};
use base64::Engine as _;
use futures_util::future::BoxFuture;
use serde::Serialize;
use serde_json::json;
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// Deadline for `logcat -d`, which only dumps what is already buffered.
const LOGCAT_TIMEOUT: Duration = Duration::from_secs(30);

pub struct AppBackend {
  app: AppHandle,
}

impl AppBackend {
  pub fn new(app: AppHandle) -> Self {
    Self { app }
  }
}

impl Backend for AppBackend {
  fn run(&self, op: Op) -> BoxFuture<'_, Result<Outcome, ApiError>> {
    Box::pin(run(self.app.clone(), op))
  }
}

pub(super) fn to_json<T: Serialize>(value: T) -> Result<Outcome, ApiError> {
  serde_json::to_value(value)
    .map(Outcome::Json)
    .map_err(|e| ApiError::failed(format!("Could not encode the reply: {e}")))
}

/// Find a device by id, then by exact display name (any case), then by AVD
/// name. A name two devices share is refused rather than guessed.
pub fn find_device(devices: &[Device], key: &str) -> Result<Device, ApiError> {
  if let Some(device) = devices.iter().find(|d| d.id == key) {
    return Ok(device.clone());
  }
  let named: Vec<&Device> = devices
    .iter()
    .filter(|d| d.display_name.eq_ignore_ascii_case(key))
    .collect();
  match named.as_slice() {
    [one] => return Ok((*one).clone()),
    [] => {}
    _ => {
      return Err(ApiError::invalid(format!(
        "{} devices are named {key:?}. Use the device id from list_devices.",
        named.len()
      )));
    }
  }
  devices
    .iter()
    .find(|d| d.avd_name == key)
    .cloned()
    .ok_or_else(|| {
      ApiError::not_found(format!(
        "No device has the id or name {key:?}. Call list_devices."
      ))
    })
}

pub(super) fn device(app: &AppHandle, key: &str) -> Result<Device, ApiError> {
  find_device(&app.state::<DeviceStore>().list(), key)
}

fn sdk_path() -> Result<String, ApiError> {
  sdk::detect_sdk()
    .map(|path| path.to_string_lossy().to_string())
    .ok_or_else(|| {
      ApiError::unavailable("The Android emulator is not installed yet. Run `emufleet setup`, or select Download and start in the EmuFleet window.")
    })
}

pub(super) fn adb_error(error: AdbError) -> ApiError {
  let message = error.to_string();
  match error {
    AdbError::NoSdk => ApiError::unavailable(message),
    AdbError::Serial(_) | AdbError::NotReady { .. } => ApiError::conflict(message),
    AdbError::Rejected(_) => ApiError::invalid(message),
    _ => ApiError::failed(message),
  }
}

/// `text` cut to at most `cap` bytes on a character boundary. Keeps the start,
/// or the end when `keep_tail`.
pub fn cap_text(text: &str, cap: usize, keep_tail: bool) -> (String, bool) {
  if text.len() <= cap {
    return (text.to_string(), false);
  }
  if keep_tail {
    let mut start = text.len() - cap;
    while !text.is_char_boundary(start) {
      start += 1;
    }
    (text[start..].to_string(), true)
  } else {
    let mut end = cap;
    while !text.is_char_boundary(end) {
      end -= 1;
    }
    (text[..end].to_string(), true)
  }
}

/// A running device's `adb` and its proved serial.
pub(super) async fn target(app: &AppHandle, key: &str) -> Result<(Adb, serial::Serial), ApiError> {
  let device = device(app, key)?;
  let adb = Adb::detect().map_err(adb_error)?;
  let serial = serial::resolve_device(&adb, &device)
    .await
    .map_err(|e| ApiError::conflict(e.to_string()))?;
  Ok((adb, serial))
}

async fn run(app: AppHandle, op: Op) -> Result<Outcome, ApiError> {
  match op {
    Op::ListDevices => to_json(commands::list_devices(app.state())),
    Op::GetDevice(a) => to_json(device(&app, &a.device_id)?),
    Op::StartDevice(a) => {
      let current = device(&app, &a.device_id)?;
      // A script cannot know what a person started, so a second start is no error.
      if matches!(
        current.status,
        DeviceStatus::Booting | DeviceStatus::Running
      ) {
        return to_json(current);
      }
      let id = current.id;
      commands::start_device(
        app.clone(),
        id.clone(),
        a.headless,
        app.state(),
        app.state(),
        app.state(),
      )
      .await
      .map_err(ApiError::from_command)?;
      to_json(device(&app, &id)?)
    }
    Op::StopDevice(a) => {
      let id = device(&app, &a.device_id)?.id;
      commands::stop_device(app.clone(), id.clone(), app.state(), app.state())
        .await
        .map_err(ApiError::from_command)?;
      to_json(device(&app, &id)?)
    }
    Op::RestartDevice(a) => {
      let id = device(&app, &a.device_id)?.id;
      commands::restart_device(
        app.clone(),
        id.clone(),
        app.state(),
        app.state(),
        app.state(),
      )
      .await
      .map_err(ApiError::from_command)?;
      to_json(device(&app, &id)?)
    }
    Op::OpenWindow(a) => match a.device_id {
      Some(key) => {
        let found = device(&app, &key)?;
        crate::windows::open_device(&app, &found, a.start).map_err(ApiError::failed)?;
        to_json(json!({ "opened": "device", "device_id": found.id }))
      }
      None => {
        crate::windows::open_fleet(&app).map_err(ApiError::failed)?;
        to_json(json!({ "opened": "fleet" }))
      }
    },
    Op::CreateDevice(a) => create(&app, a).await,
    Op::DeleteDevice(a) => {
      let id = device(&app, &a.device_id)?.id;
      commands::delete_device(id.clone(), app.state(), app.state(), app.state())
        .await
        .map_err(ApiError::from_command)?;
      to_json(json!({ "deleted": true, "device_id": id }))
    }
    Op::ListImages => to_json(
      commands::list_installed_images_cmd(sdk_path()?)
        .await
        .map_err(ApiError::from_command)?,
    ),
    Op::ListProfiles(a) => to_json(profiles(&a)),
    Op::Screenshot(a) => screenshot(&app, a).await,
    Op::Shell(a) => shell_command(&app, a).await,
    Op::InstallApk(a) => install(&app, a).await,
    Op::SetLocation(a) => location(&app, a).await,
    Op::ListSnapshots(a) => {
      let id = device(&app, &a.device_id)?.id;
      to_json(
        commands::list_snapshots(id, app.state())
          .await
          .map_err(ApiError::from_command)?,
      )
    }
    Op::SaveSnapshot(a) => snapshot(&app, a, true).await,
    Op::LoadSnapshot(a) => snapshot(&app, a, false).await,
    Op::LogcatTail(a) => logcat(&app, a).await,
    Op::ListRoutes => to_json(crate::egress::service::library_view()),
    Op::AddProxy(a) => add_proxy(a).await,
    Op::ImportRoutes(a) => import_routes(a),
    Op::CheckRoute(a) => to_json(
      commands::egress_check(a.route_id, app.state())
        .await
        .map_err(ApiError::from_command)?,
    ),
    Op::AssignRoute(a) => assign_route(&app, a).await,
    Op::Input(op) => super::input::run(&app, op).await,
    Op::Apps(op) => super::apps::run(&app, op).await,
    Op::Hardware(op) => super::hardware::run(&app, op).await,
    Op::Network(op) => super::network::run(&app, op).await,
    Op::Lifecycle(op) => super::lifecycle::run(&app, op).await,
    Op::Macros(op) => super::macros::run(&app, op).await,
    Op::Extras(op) => super::extras::run(&app, op).await,
    Op::Folder(a) => super::folder::run(&app, a).await,
    Op::Compat(op) => super::compat::run(&app, op).await,
    Op::SetupState => to_json(commands::setup::setup_state(&app.state())),
    Op::StartSetup(a) => {
      if !commands::setup::start_setup(&app, a.accept_licenses, a.image) {
        return Err(ApiError::conflict(
          "Setup is running already. GET /v1/setup shows how far it is.",
        ));
      }
      to_json(commands::setup::setup_state(&app.state()))
    }
    Op::ApiOff => {
      super::turn_off(&app);
      to_json(json!({ "enabled": false }))
    }
    Op::DeleteRoute(a) => {
      commands::egress_delete(a.route_id.clone(), app.state())
        .await
        .map_err(ApiError::from_command)?;
      to_json(json!({ "deleted": true, "route_id": a.route_id }))
    }
  }
}

async fn add_proxy(a: AddProxyArgs) -> Result<Outcome, ApiError> {
  let input = crate::egress::model::ProxyInput {
    id: None,
    name: a.name,
    tags: a.tags,
    link: a.link,
    protocol: a.protocol,
    host: a.host,
    port: a.port,
    username: a.username.map(Some),
    password: a.password.map(Some),
    cipher: a.cipher,
  };
  to_json(
    crate::egress::service::save_proxy(input)
      .await
      .map_err(ApiError::from_command)?,
  )
}

/// Save every item that parses and is not saved yet, and report the rest.
fn import_routes(a: ImportArgs) -> Result<Outcome, ApiError> {
  let preview = crate::egress::service::preview(&a.text, a.default_protocol);
  let lines: Vec<usize> = preview
    .items
    .iter()
    .filter(|item| item.ok && item.duplicate_of.is_none())
    .map(|item| item.line)
    .collect();
  let errors: Vec<serde_json::Value> = preview
    .items
    .iter()
    .filter_map(|item| {
      let error = item.error.as_ref()?;
      Some(json!({ "line": item.line, "error": error }))
    })
    .collect();
  let duplicates = preview
    .items
    .iter()
    .filter(|item| item.duplicate_of.is_some())
    .count();
  let result = crate::egress::service::commit(&a.text, &lines, a.default_protocol)
    .map_err(ApiError::from_command)?;
  to_json(json!({
    "format": preview.format,
    "added": result.added,
    "ids": result.ids,
    "duplicates": duplicates,
    "errors": errors,
  }))
}

async fn assign_route(app: &AppHandle, a: AssignArgs) -> Result<Outcome, ApiError> {
  let device = device(app, &a.device_id)?;
  to_json(
    crate::egress::service::assign(&device, a.route_id.as_deref())
      .await
      .map_err(ApiError::from_command)?,
  )
}

fn profiles(args: &ProfilesArgs) -> Vec<catalog::DevicePreset> {
  let query = args
    .query
    .as_deref()
    .map(str::trim)
    .filter(|q| !q.is_empty())
    .map(str::to_lowercase);
  commands::list_device_presets()
    .into_iter()
    .filter(|p| {
      query.as_deref().is_none_or(|q| {
        p.id.to_lowercase().contains(q)
          || p.brand.to_lowercase().contains(q)
          || p.display_name.to_lowercase().contains(q)
      })
    })
    .collect()
}

async fn create(app: &AppHandle, a: CreateArgs) -> Result<Outcome, ApiError> {
  let preset = catalog::find_preset(&a.profile_id).ok_or_else(|| {
    ApiError::invalid(format!(
      "No profile has the id {:?}. Call list_device_profiles.",
      a.profile_id
    ))
  })?;
  let image = commands::list_installed_images_cmd(sdk_path()?)
    .await
    .map_err(ApiError::from_command)?
    .into_iter()
    .find(|image| image.package == a.image)
    .ok_or_else(|| {
      ApiError::invalid(format!(
        "{:?} is not an installed system image. Call list_images.",
        a.image
      ))
    })?;
  if image.api_major.is_none() {
    return Err(ApiError::invalid(format!(
      "{} has no numeric API level, so a device cannot be built on it.",
      image.package
    )));
  }
  let display_name = a
    .name
    .map(|n| n.trim().to_string())
    .filter(|n| !n.is_empty())
    .unwrap_or(preset.display_name);
  let created = commands::create_device(
    commands::CreateDeviceArgs {
      preset_id: a.profile_id,
      display_name,
      api_level: image.api_level,
      abi: image.abi,
      tag: image.tag,
    },
    app.state(),
  )
  .await
  .map_err(ApiError::from_command)?;
  to_json(created)
}

async fn screenshot(app: &AppHandle, a: ScreenshotArgs) -> Result<Outcome, ApiError> {
  let id = device(app, &a.device_id)?.id;
  let options = ScreenshotOptions {
    save: a.save_to_directory.is_some(),
    directory: a.save_to_directory,
    inline: true,
    ..ScreenshotOptions::default()
  };
  let shot = commands::take_screenshot(id, Some(options), app.state())
    .await
    .map_err(ApiError::from_command)?;
  let data_url = shot
    .data_url
    .as_deref()
    .ok_or_else(|| ApiError::failed("The screenshot came back without an image."))?;
  let png = base64::engine::general_purpose::STANDARD
    .decode(
      data_url
        .strip_prefix("data:image/png;base64,")
        .unwrap_or(data_url),
    )
    .map_err(|e| ApiError::failed(format!("The screenshot came back damaged: {e}")))?;
  let fitted = super::image::fit(
    &png,
    a.max_width,
    a.format,
    a.quality.unwrap_or(super::image::DEFAULT_QUALITY),
  )
  .map_err(ApiError::failed)?;
  Ok(Outcome::Image {
    base64: fitted.base64,
    mime: fitted.mime,
    details: json!({
      "device_id": shot.device_id,
      "captured_at": shot.captured_at,
      "width": fitted.width,
      "height": fitted.height,
      "screen_width": shot.width,
      "screen_height": shot.height,
      "bytes": fitted.bytes,
      "path": shot.path,
    }),
  })
}

async fn shell_command(app: &AppHandle, a: ShellArgs) -> Result<Outcome, ApiError> {
  let (adb, serial) = target(app, &a.device_id).await?;
  let timeout = Duration::from_secs(a.timeout_secs());
  let captured = shell::run(&adb, &serial, &[a.command], Quoting::Raw, timeout)
    .await
    .map_err(adb_error)?;
  let (stdout, cut_out) = cap_text(
    &captured.stdout_text(),
    tools::SHELL_OUTPUT_CAP_BYTES,
    false,
  );
  let (stderr, cut_err) = cap_text(
    &captured.stderr_text(),
    tools::SHELL_OUTPUT_CAP_BYTES,
    false,
  );
  to_json(json!({
    "exit_code": captured.code,
    "stdout": stdout,
    "stderr": stderr,
    "truncated": captured.truncated || cut_out || cut_err,
  }))
}

async fn install(app: &AppHandle, a: InstallArgs) -> Result<Outcome, ApiError> {
  let id = device(app, &a.device_id)?.id;
  let options = crate::adb::install::InstallOptions {
    reinstall: a.reinstall,
    allow_test: a.allow_test,
    allow_downgrade: a.allow_downgrade,
    grant_permissions: a.grant_permissions,
    abi: None,
  };
  let outcome = commands::install_apk(app.clone(), id, a.path, Some(options), None, app.state())
    .await
    .map_err(ApiError::from_command)?;
  if !outcome.success {
    let diagnosis = &outcome.diagnosis;
    let message = match &diagnosis.hint {
      Some(hint) => format!("{} {hint}", diagnosis.summary),
      None => diagnosis.summary.clone(),
    };
    return Err(ApiError::new(422, "install_failed", message));
  }
  to_json(outcome)
}

async fn location(app: &AppHandle, a: LocationArgs) -> Result<Outcome, ApiError> {
  let id = device(app, &a.device_id)?.id;
  let request = commands::SetLocationRequest {
    device_id: id,
    latitude: a.latitude,
    longitude: a.longitude,
    altitude: a.altitude,
    satellites: None,
    speed_knots: None,
    bearing_degrees: None,
  };
  to_json(
    commands::set_location(request, app.state())
      .await
      .map_err(ApiError::from_command)?,
  )
}

async fn snapshot(app: &AppHandle, a: SnapshotArgs, save: bool) -> Result<Outcome, ApiError> {
  let id = device(app, &a.device_id)?.id;
  if save {
    to_json(
      commands::save_snapshot(id, a.name, app.state())
        .await
        .map_err(ApiError::from_command)?,
    )
  } else {
    commands::load_snapshot(id.clone(), a.name.clone(), app.state())
      .await
      .map_err(ApiError::from_command)?;
    to_json(json!({ "loaded": a.name, "device_id": id }))
  }
}

/// The last `count` lines. `logcat -t` counts entries, and an entry can have
/// several lines. Pure.
fn last_lines(text: &str, count: usize) -> &str {
  let text = text.trim_end_matches('\n');
  match count.checked_sub(1) {
    None => "",
    Some(before) => text
      .rmatch_indices('\n')
      .nth(before)
      .map_or(text, |(at, _)| &text[at + 1..]),
  }
}

async fn logcat(app: &AppHandle, a: LogcatArgs) -> Result<Outcome, ApiError> {
  let (adb, serial) = target(app, &a.device_id).await?;
  let args: Vec<String> = ["logcat", "-d", "-t", &a.line_count().to_string()]
    .iter()
    .map(|s| s.to_string())
    .collect();
  let captured = shell::run(&adb, &serial, &args, Quoting::Quoted, LOGCAT_TIMEOUT)
    .await
    .map_err(adb_error)?;
  if !captured.success() {
    return Err(ApiError::failed(format!(
      "logcat failed: {}",
      captured.combined_text()
    )));
  }
  let log = captured.stdout_text();
  let (text, cut) = cap_text(
    last_lines(&log, a.line_count() as usize),
    tools::LOGCAT_OUTPUT_CAP_BYTES,
    true,
  );
  to_json(json!({
    "lines": text.lines().count(),
    "truncated": captured.truncated || cut,
    "text": text,
  }))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_log_is_cut_to_the_lines_that_were_asked_for() {
    assert_eq!(last_lines("a\nb\nc\n", 2), "b\nc");
    assert_eq!(last_lines("a\nb", 5), "a\nb");
    assert_eq!(last_lines("", 1), "");
    assert_eq!(last_lines("a", 0), "");
  }

  fn device(id: &str, name: &str, avd: &str) -> Device {
    Device {
      id: id.into(),
      display_name: name.into(),
      avd_name: avd.into(),
      ..Device::default()
    }
  }

  #[test]
  fn devices_are_found_by_id_name_or_avd() {
    let fleet = [
      device("id-1", "Pixel 8", "emufleet_1"),
      device("id-2", "Galaxy", "emufleet_2"),
    ];
    assert_eq!(find_device(&fleet, "id-2").expect("id").id, "id-2");
    assert_eq!(find_device(&fleet, "pixel 8").expect("name").id, "id-1");
    assert_eq!(find_device(&fleet, "emufleet_2").expect("avd").id, "id-2");
    assert_eq!(
      find_device(&fleet, "nope").expect_err("missing").status,
      404
    );
  }

  #[test]
  fn a_shared_name_is_refused() {
    let fleet = [device("a", "Pixel", "x"), device("b", "pixel", "y")];
    assert_eq!(
      find_device(&fleet, "Pixel").expect_err("ambiguous").status,
      400
    );
    assert_eq!(find_device(&fleet, "b").expect("id still works").id, "b");
  }

  #[test]
  fn cap_text_respects_char_boundaries() {
    assert_eq!(cap_text("short", 10, false), ("short".into(), false));
    assert_eq!(cap_text("abcdef", 3, false), ("abc".into(), true));
    assert_eq!(cap_text("abcdef", 3, true), ("def".into(), true));
    // "é" is two bytes; a cut through it moves to the boundary.
    assert_eq!(cap_text("aéb", 2, false), ("a".into(), true));
    assert_eq!(cap_text("aéb", 2, true), ("b".into(), true));
  }

  #[test]
  fn profiles_filter_by_query() {
    let all = profiles(&ProfilesArgs::default());
    assert!(all.len() > 10);
    let pixels = profiles(&ProfilesArgs {
      query: Some("PIXEL".into()),
    });
    assert!(!pixels.is_empty());
    assert!(pixels.len() < all.len());
    assert!(
      profiles(&ProfilesArgs {
        query: Some("no such phone zz".into())
      })
      .is_empty()
    );
  }
}
