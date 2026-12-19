//! GPS and route-playback commands.
//!
//! The work is in [`crate::widgets::geo`], which knows nothing about Tauri.
//! This module resolves a device id to a console target, wires the playback
//! engine's two sinks to the console pool and the app's event bus, and hands
//! the results back.
//!
//! Every command here is an `async fn`. A plain `pub fn` marked
//! `#[tauri::command]` runs inline on the IPC thread, and every one of these
//! waits on a socket or a file; a single unreachable emulator would freeze the
//! window.
//!
//! # `geo fix` takes longitude first
//!
//! The reversal happens once, in [`crate::widgets::geo::fix_verb`]. Nothing in
//! this file reorders a coordinate, and nothing should: the request types here
//! are latitude-first because that is what a map hands you.

use crate::console::pool::COMMAND_TIMEOUT;
use crate::console::{ConsoleError, ConsoleErrorKind, ConsoleReply, ConsoleTarget, Verb, pool};
use crate::device::{Device, DeviceStore};
use crate::sdk;
use crate::widgets::geo::playback::{
  EVENT_ROUTE_PROGRESS, FixSink, PlaybackState, ProgressSink, RouteProgress, RouteStatus,
};
use crate::widgets::geo::preview::RoutePreview;
use crate::widgets::geo::route::PlaybackOptions;
use crate::widgets::geo::{self, Fix, FixSource, GeoError, GeoErrorKind, LastFix};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};

/// Turn a device id into something the console pool can reach.
///
/// Refuses a device that is not up rather than letting the pool discover it as
/// a connection failure: "Pixel 8 is not running" is an answer a user can act
/// on, and "could not reach the console on port 0" is not.
fn resolve(id: &str, devices: &DeviceStore) -> Result<ConsoleTarget, GeoError> {
  let device: Device = devices.get(id).ok_or_else(|| {
    GeoError::new(
      GeoErrorKind::DeviceUnreachable,
      format!("no device with the id {id} is in the catalog"),
    )
  })?;
  if !device.status.is_active() || device.port == 0 {
    return Err(GeoError::new(
      GeoErrorKind::DeviceUnreachable,
      format!(
        "{} is not running, so it has no console to send a location to",
        device.display_name
      ),
    ));
  }
  Ok(ConsoleTarget {
    instance_id: device.instance_id,
    port: device.port,
    // The fallback transport is optional: without an SDK there is no adb, and
    // the pool reports that instead of pretending it could retry.
    adb_path: sdk::detect_sdk().map(|sdk| sdk::get_adb_path(&sdk)),
  })
}

/// The device's display name, for a message a person has to read. Falls back to
/// the id, which is still better than nothing.
fn label(id: &str, devices: &DeviceStore) -> String {
  devices
    .get(id)
    .map_or_else(|| id.to_string(), |device| device.display_name)
}

/// Send one fix and turn a console refusal into a sentence that names the
/// device and quotes the emulator. A console that does not answer in
/// `timeout` is a failure.
async fn send_fix(
  target: &ConsoleTarget,
  name: &str,
  fix: &Fix,
  timeout: Duration,
) -> Result<(), GeoError> {
  fix.validate()?;
  let verb = geo::fix_verb(fix);
  pool()
    .execute_with(target, &verb, timeout)
    .await
    .map_err(|error| {
      GeoError::new(
        match error.kind {
          ConsoleErrorKind::Invalid => GeoErrorKind::InvalidCoordinate,
          ConsoleErrorKind::Unreachable | ConsoleErrorKind::Unsupported => {
            GeoErrorKind::DeviceUnreachable
          }
          _ => GeoErrorKind::Console,
        },
        format!(
          "could not set the location on {name}: the emulator answered '{}' to '{}'",
          error.message,
          verb.render()
        ),
      )
    })?;
  Ok(())
}

/// The console pool, behind the engine's delivery trait.
struct ConsoleFixSink {
  target: ConsoleTarget,
  device_id: String,
  device_name: String,
}

impl ConsoleFixSink {
  fn new(device_id: &str, devices: &DeviceStore) -> Result<Self, GeoError> {
    Ok(Self {
      target: resolve(device_id, devices)?,
      device_id: device_id.to_string(),
      device_name: label(device_id, devices),
    })
  }
}

impl FixSink for ConsoleFixSink {
  fn send(
    &self,
    fix: Fix,
    deadline: Duration,
  ) -> Pin<Box<dyn Future<Output = Result<(), GeoError>> + Send + '_>> {
    Box::pin(async move {
      send_fix(&self.target, &self.device_name, &fix, deadline).await?;
      // Remembered here rather than in the engine, so `get_location` answers
      // with where a playing route has actually reached rather than with the
      // last pin somebody dropped by hand.
      geo::state().remember(
        &self.device_id,
        LastFix {
          fix,
          bearing_degrees: None,
          source: FixSource::Route,
          sent_at: Utc::now(),
        },
      );
      Ok(())
    })
  }
}

/// The app's event bus, behind the engine's progress trait.
struct TauriProgress {
  app: AppHandle,
}

impl ProgressSink for TauriProgress {
  fn emit(&self, progress: &RouteProgress) {
    if let Err(e) = self.app.emit(EVENT_ROUTE_PROGRESS, progress) {
      log::warn!(
        "could not emit {EVENT_ROUTE_PROGRESS} for {}: {e}",
        progress.device_id
      );
    }
  }
}

// ---------------------------------------------------------------------------
// A single position
// ---------------------------------------------------------------------------

/// What [`set_location`] takes.
///
/// A struct rather than eight loose parameters, so the frontend sends one
/// object and a new optional field does not reorder anything.
///
/// **Latitude first here, longitude first on the wire.** The swap happens in
/// `geo::fix_verb` and nowhere else.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetLocationRequest {
  pub device_id: String,
  pub latitude: f64,
  pub longitude: f64,
  #[serde(default)]
  pub altitude: Option<f64>,
  /// 1–12. Omitted means the emulator's positional argument is omitted too,
  /// unless a speed forces it; see `geo::fill_positional`.
  #[serde(default)]
  pub satellites: Option<u8>,
  /// Ground speed in knots, which is the unit `geo fix` takes.
  #[serde(default)]
  pub speed_knots: Option<f64>,
  /// Heading in degrees, remembered for the UI. It is **not** sent to the
  /// device: `geo fix` has no bearing argument and Android reports `bear=0.0`
  /// for every fix delivered this way.
  #[serde(default)]
  pub bearing_degrees: Option<f64>,
}

/// Drop a pin on a device.
///
/// Refuses while a route is playing. A manual fix during playback would be
/// overwritten within a second and the user would be left thinking the control
/// was broken; being told to stop the route first is the honest answer. A
/// paused or stopped route does not block anything.
#[tauri::command]
pub async fn set_location(
  request: SetLocationRequest,
  devices: State<'_, DeviceStore>,
) -> Result<LastFix, GeoError> {
  let target = resolve(&request.device_id, &devices)?;
  let name = label(&request.device_id, &devices);

  if let Some(status) = geo::state().players().status(&request.device_id)
    && status.state == PlaybackState::Playing
  {
    return Err(GeoError::new(
      GeoErrorKind::WrongState,
      format!(
        "a route is playing on {name} and would overwrite this position within a second; \
         pause or stop it first"
      ),
    ));
  }

  let fix = Fix {
    latitude: request.latitude,
    longitude: request.longitude,
    altitude: request.altitude,
    satellites: request.satellites,
    speed_knots: request.speed_knots,
  };
  send_fix(&target, &name, &fix, COMMAND_TIMEOUT).await?;

  let last = LastFix {
    fix,
    bearing_degrees: request.bearing_degrees,
    source: FixSource::Manual,
    sent_at: Utc::now(),
  };
  geo::state().remember(&request.device_id, last.clone());
  Ok(last)
}

/// The last fix this application sent to a device.
///
/// # This is not a read from the device
///
/// The emulator console has no verb that reports a device's position — the
/// whole `geo` family is `fix`, `nmea` and `gnss`, all writes. So this answers
/// with what EmuFleet last sent, which is `None` before the first fix of a
/// session. Anything else would be a guess dressed as a reading.
#[tauri::command]
pub async fn get_location(device_id: String) -> Result<Option<LastFix>, GeoError> {
  Ok(geo::state().last_fix(&device_id))
}

/// The `$GPGGA` and `$GPRMC` a real GPS would emit at a position.
///
/// Pure, and takes no device: it is what makes [`send_nmea`] usable without
/// hand-writing a sentence and getting the `ddmm.mmmm` conversion or the XOR
/// checksum wrong. Both sentences are stamped with the host's current UTC
/// instant, which is what a receiver reporting a fix *now* would carry.
///
/// The `$GPRMC` is the one that carries a heading — the only route this feature
/// has to a bearing at all, since `geo fix` has no such argument.
#[tauri::command]
pub async fn build_nmea(request: BuildNmeaRequest) -> Result<NmeaSentences, GeoError> {
  let position = geo::Coordinate {
    latitude: request.latitude,
    longitude: request.longitude,
    altitude: request.altitude,
  };
  position.validate()?;
  let satellites = request.satellites.unwrap_or(geo::DEFAULT_SATELLITES);
  if !(1..=12).contains(&satellites) {
    return Err(GeoError::new(
      GeoErrorKind::InvalidCoordinate,
      format!("the emulator tracks 1 to 12 satellites; {satellites} was asked for"),
    ));
  }
  let now = Utc::now();
  let sentences = NmeaSentences {
    gga: geo::nmea::gpgga(position, now, satellites),
    rmc: geo::nmea::gprmc(
      position,
      now,
      request.speed_knots.unwrap_or(0.0),
      request.bearing_degrees.unwrap_or(0.0),
    ),
  };
  // The generator and the gate must not be able to disagree; if they ever do,
  // the caller finds out here rather than by watching an OK do nothing.
  geo::nmea::validate(&sentences.gga)?;
  geo::nmea::validate(&sentences.rmc)?;
  Ok(sentences)
}

/// What [`build_nmea`] takes.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildNmeaRequest {
  pub latitude: f64,
  pub longitude: f64,
  #[serde(default)]
  pub altitude: Option<f64>,
  #[serde(default)]
  pub satellites: Option<u8>,
  #[serde(default)]
  pub speed_knots: Option<f64>,
  #[serde(default)]
  pub bearing_degrees: Option<f64>,
}

/// A generated pair of sentences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NmeaSentences {
  /// `$GPGGA`: position, altitude, satellites.
  pub gga: String,
  /// `$GPRMC`: position, ground speed, course, date.
  pub rmc: String,
}

/// Send a raw NMEA sentence.
///
/// # It is very likely to do nothing, and that is measured
///
/// On Android emulator 36.2.12.0 with `google_apis_playstore;android-36`, the
/// console answers `OK` to `geo nmea` and the sentence never reaches the guest's
/// location provider: fourteen consecutive valid `$GPGGA` + `$GPRMC` pairs left
/// `dumpsys location` reporting the position a `geo fix` had set minutes
/// earlier. The console also answers `OK` to a wrong checksum, to `$GPGSV` and
/// to a non-`$GP` talker, so it validates nothing either.
///
/// The command exists because the verb is real, because a `-gps <device>` setup
/// or a different emulator build may consume it, and because the sentence
/// generator behind it is genuinely useful. The UI must show
/// `geo.nmea.notDelivered` beside it. A `Ok` from here means the console
/// accepted the line, and nothing more.
#[tauri::command]
pub async fn send_nmea(
  device_id: String,
  sentence: String,
  devices: State<'_, DeviceStore>,
) -> Result<ConsoleReply, GeoError> {
  let target = resolve(&device_id, &devices)?;
  let name = label(&device_id, &devices);
  // The only gate there is: the console has none.
  geo::nmea::validate(&sentence)?;
  pool()
    .execute(&target, &Verb::GeoNmea { sentence })
    .await
    .map_err(|error: ConsoleError| {
      GeoError::new(
        GeoErrorKind::Console,
        format!("{name} refused that NMEA sentence: {}", error.message),
      )
    })
}

// ---------------------------------------------------------------------------
// Routes
// ---------------------------------------------------------------------------

/// What [`load_route`] takes.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadRouteRequest {
  /// The route is loaded *against a device*, so play, pause, stop and status
  /// all have something to address. Loading the same file for two devices is
  /// two calls and two independent playbacks.
  pub device_id: String,
  /// Path to a GPX, KML or KMZ file on this machine.
  pub path: String,
  /// Planning options. The plan is built now, so an option that changes the
  /// timeline — the assumed speed, whether to honour the document's own
  /// timestamps — belongs here rather than at play time. The wall-clock
  /// multiplier can also be changed later with `set_route_speed`, because it
  /// is not part of the plan.
  #[serde(default)]
  pub options: Option<PlaybackOptions>,
}

/// Read a GPX, KML or KMZ file and plan it for a device.
///
/// Replaces anything already loaded for that device, cancelling a playback in
/// progress. The parse and the plan both happen here, so a malformed document
/// or an impossible duration is reported while the user is still looking at the
/// file picker rather than when they press play.
#[tauri::command]
pub async fn load_route(request: LoadRouteRequest) -> Result<RouteStatus, GeoError> {
  let options = request.options.unwrap_or_default();
  options.validate()?;
  let path = PathBuf::from(&request.path);
  // Parsing a 64 MB document is not something to do on the IPC thread even from
  // an async command: the read and the XML pass are both blocking.
  let route = tokio::task::spawn_blocking(move || geo::gpx::load(&path))
    .await
    .map_err(|e| {
      GeoError::new(
        GeoErrorKind::UnreadableFile,
        format!("reading the route file did not finish: {e}"),
      )
    })??;
  geo::state()
    .players()
    .load(&request.device_id, route, options)
}

/// Start a route, or resume a paused one.
///
/// Idempotent: calling it on a route that is already playing succeeds and does
/// nothing, so two clicks on a play button cannot start two playbacks.
#[tauri::command]
pub async fn play_route(
  device_id: String,
  app: AppHandle,
  devices: State<'_, DeviceStore>,
) -> Result<RouteStatus, GeoError> {
  let fixes = Arc::new(ConsoleFixSink::new(&device_id, &devices)?);
  let progress = Arc::new(TauriProgress { app });
  geo::state().players().play(&device_id, fixes, progress)
}

/// Hold a route where it is. Playing again resumes from the same sample.
#[tauri::command]
pub async fn pause_route(device_id: String) -> Result<RouteStatus, GeoError> {
  geo::state().players().pause(&device_id)
}

/// Stop a route and rewind it to the start. The route stays loaded.
///
/// The device keeps whatever position it was last given: there is no "previous
/// location" to restore, because nothing can be read back from the emulator.
#[tauri::command]
pub async fn stop_route(device_id: String) -> Result<RouteStatus, GeoError> {
  geo::state().players().stop(&device_id)
}

/// Move a device's route to sample `index`, playing, paused or idle.
///
/// While the route does not play, the fix at the new position is sent once, so
/// the device and the map agree. The device must run for that, so a seek on a
/// stopped device is refused.
#[tauri::command]
pub async fn seek_route(
  device_id: String,
  index: usize,
  app: AppHandle,
  devices: State<'_, DeviceStore>,
) -> Result<RouteStatus, GeoError> {
  let fixes = ConsoleFixSink::new(&device_id, &devices)?;
  let progress = TauriProgress { app };
  geo::state()
    .players()
    .seek(&device_id, index, &fixes, &progress)
    .await
}

/// The loaded route's path, made short for the map, or `None` if no route is
/// loaded. Read once per route: [`RouteStatus`] carries the route id to
/// compare.
#[tauri::command]
pub async fn route_preview(device_id: String) -> Result<Option<RoutePreview>, GeoError> {
  Ok(geo::state().players().preview(&device_id))
}

/// Where a device's route is, or `None` if none is loaded.
#[tauri::command]
pub async fn route_status(device_id: String) -> Result<Option<RouteStatus>, GeoError> {
  Ok(geo::state().players().status(&device_id))
}

/// Change the wall-clock multiplier, playing or not.
///
/// The plan is in route time and is not rebuilt, so this is instant and the
/// route keeps its position. Takes effect on the next tick.
#[tauri::command]
pub async fn set_route_speed(device_id: String, multiplier: f64) -> Result<RouteStatus, GeoError> {
  geo::state().players().set_speed(&device_id, multiplier)
}

/// Turn looping on or off, playing or not.
#[tauri::command]
pub async fn set_route_looping(device_id: String, looping: bool) -> Result<RouteStatus, GeoError> {
  geo::state().players().set_looping(&device_id, looping)
}

/// Unload a device's route. Stops any playback first.
///
/// The device keeps its position, and so does the last fix: the device is
/// still where the route left it.
#[tauri::command]
pub async fn clear_route(device_id: String) -> Result<(), GeoError> {
  geo::state().players().forget(&device_id);
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::{label, resolve};
  use crate::device::{Device, DeviceStatus, DeviceStore};
  use crate::widgets::geo::GeoErrorKind;

  fn store_with(device: Device) -> (DeviceStore, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    store.insert(device).expect("insert");
    (store, dir)
  }

  fn running() -> Device {
    Device {
      id: "dev-1".to_string(),
      display_name: "Pixel 8".to_string(),
      avd_name: "Pixel_8".to_string(),
      instance_id: "Pixel_8#1".to_string(),
      status: DeviceStatus::Running,
      port: 5554,
      ..Device::default()
    }
  }

  #[test]
  fn a_running_device_resolves_to_its_instance_and_port() {
    let (store, _dir) = store_with(running());
    let target = resolve("dev-1", &store).expect("resolve");
    assert_eq!(target.instance_id, "Pixel_8#1");
    assert_eq!(target.port, 5554);
  }

  #[test]
  fn an_unknown_device_is_named_in_the_refusal() {
    let (store, _dir) = store_with(running());
    let error = resolve("nope", &store).expect_err("unknown");
    assert_eq!(error.kind, GeoErrorKind::DeviceUnreachable);
    assert!(error.message.contains("nope"), "{}", error.message);
  }

  #[test]
  fn a_stopped_device_is_refused_by_display_name_not_by_port_zero() {
    let (store, _dir) = store_with(Device {
      status: DeviceStatus::Stopped,
      port: 0,
      ..running()
    });
    let error = resolve("dev-1", &store).expect_err("stopped");
    assert_eq!(error.kind, GeoErrorKind::DeviceUnreachable);
    assert!(error.message.contains("Pixel 8"), "{}", error.message);
    assert!(error.message.contains("not running"), "{}", error.message);
  }

  /// A record left `Running` by a crashed session can still carry a zero port.
  /// Sending to port 0 is meaningless, so it is caught before the pool sees it.
  #[test]
  fn a_running_record_with_no_port_is_refused() {
    let (store, _dir) = store_with(Device {
      port: 0,
      ..running()
    });
    assert!(resolve("dev-1", &store).is_err());
  }

  /// A booting device already owns its console port and answers on it.
  #[test]
  fn a_booting_device_is_reachable() {
    let (store, _dir) = store_with(Device {
      status: DeviceStatus::Booting,
      ..running()
    });
    assert!(resolve("dev-1", &store).is_ok());
  }

  #[test]
  fn a_devices_label_falls_back_to_its_id() {
    let (store, _dir) = store_with(running());
    assert_eq!(label("dev-1", &store), "Pixel 8");
    assert_eq!(label("ghost", &store), "ghost");
  }

  #[tokio::test]
  async fn build_nmea_answers_with_two_sentences_that_pass_the_validator() {
    let sentences = super::build_nmea(super::BuildNmeaRequest {
      latitude: 35.6812,
      longitude: 139.7671,
      altitude: Some(20.0),
      satellites: Some(9),
      speed_knots: Some(15.0),
      bearing_degrees: Some(148.1),
    })
    .await
    .expect("build");
    assert!(sentences.gga.starts_with("$GPGGA,"), "{}", sentences.gga);
    assert!(sentences.rmc.starts_with("$GPRMC,"), "{}", sentences.rmc);
    // Longitude first is a wire concern; NMEA is latitude first, and both
    // sentences must carry Tokyo rather than a mirrored coordinate.
    assert!(sentences.gga.contains("3540.8720,N"), "{}", sentences.gga);
    assert!(sentences.gga.contains("13946.0260,E"), "{}", sentences.gga);
    assert!(sentences.rmc.contains(",15.0,148.1,"), "{}", sentences.rmc);
    assert!(crate::widgets::geo::nmea::validate(&sentences.gga).is_ok());
    assert!(crate::widgets::geo::nmea::validate(&sentences.rmc).is_ok());
  }

  #[tokio::test]
  async fn build_nmea_refuses_an_impossible_position_or_satellite_count() {
    let error = super::build_nmea(super::BuildNmeaRequest {
      latitude: 91.0,
      longitude: 0.0,
      altitude: None,
      satellites: None,
      speed_knots: None,
      bearing_degrees: None,
    })
    .await
    .expect_err("latitude");
    assert_eq!(error.kind, GeoErrorKind::InvalidCoordinate);

    let error = super::build_nmea(super::BuildNmeaRequest {
      latitude: 0.0,
      longitude: 0.0,
      altitude: None,
      satellites: Some(13),
      speed_knots: None,
      bearing_degrees: None,
    })
    .await
    .expect_err("satellites");
    assert!(error.message.contains("1 to 12"), "{}", error.message);
  }

  #[tokio::test]
  async fn a_device_with_no_route_reports_no_status_rather_than_an_error() {
    assert!(
      super::route_status("device-that-has-never-had-a-route".to_string())
        .await
        .expect("status")
        .is_none()
    );
    assert!(
      super::get_location("device-that-has-never-had-a-fix".to_string())
        .await
        .expect("location")
        .is_none()
    );
  }

  #[test]
  fn the_request_shapes_deserialise_from_the_camel_case_the_frontend_sends() {
    let request: super::SetLocationRequest = serde_json::from_str(
      r#"{"deviceId":"dev-1","latitude":51.5072,"longitude":-0.1276,"speedKnots":12.0}"#,
    )
    .expect("deserialize");
    assert_eq!(request.device_id, "dev-1");
    assert_eq!(request.altitude, None);
    assert_eq!(request.speed_knots, Some(12.0));

    let load: super::LoadRouteRequest =
      serde_json::from_str(r#"{"deviceId":"dev-1","path":"/tmp/a.gpx"}"#).expect("deserialize");
    assert!(load.options.is_none());

    let with_options: super::LoadRouteRequest = serde_json::from_str(
      r#"{"deviceId":"d","path":"/a.gpx","options":{"speedMultiplier":2.0,"looping":true,"defaultSpeedMps":8.0,"satellites":7,"useDocumentTime":false}}"#,
    )
    .expect("deserialize");
    let options = with_options.options.expect("options");
    assert_eq!(options.satellites, 7);
    assert!(options.looping);
    assert!(!options.use_document_time);
  }
}
