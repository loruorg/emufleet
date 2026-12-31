//! The live-tile and input-injection command surface.
//!
//! All of the real work is in [`crate::stream`], which knows nothing about
//! Tauri or the device store. This module turns a device id into the
//! [`Driver`] for its running instance, works out where a tile click lands,
//! and hands the result back.
//!
//! # Every command is `async`
//!
//! A `#[tauri::command] pub fn` compiles to `ExecutionContext::Blocking` and
//! runs inline on the thread that dispatches IPC. A `screencap` takes about
//! half a second, so one of these on the IPC thread would visibly freeze the
//! window on every frame.
//!
//! # Who it is talking to
//!
//! A console port is a lease that the pool re-issues the moment a device stops,
//! so `emulator-5554` belongs to the next device to start. The first command
//! for a running instance asks the console at that port which AVD it is
//! running ([`crate::adb::serial::resolve_device`]). The proof is kept for that
//! instance (its instance id, port and boot start), so a tap does not start a
//! process to prove it again. A restart is a new instance and is proved again.
//!
//! # Where the frames come from
//!
//! From the emulator's gRPC service when it has one ([`crate::grpc`]): frames
//! pushed when the screen changes. Else from `adb exec-out screencap`.
//!
//! # Where the screen size comes from
//!
//! Never from `wm size`, which reports the physical size whatever the rotation
//! (measured: still `1080x2424` while `screencap` returned a 2424x1080 frame).
//! It comes from the last frame, cached for [`frames::GEOMETRY_MAX_AGE`]. A
//! device that is not streaming asks gRPC for its rotation (one call of about
//! 3 ms), or pays one capture without gRPC, and then a rotation is picked up
//! within that window.

use crate::device::{Device, DeviceStore};
use crate::stream::driver::{Driver, drivers};
use crate::stream::frames::{
  self, AdbFrameSource, DEFAULT_TILE_FPS, Feed, FrameSource, Liveness, StreamId, StreamPlan,
  StreamStatus, streams,
};
use crate::stream::input::{
  DevicePoint, Fit, Injected, MAX_HOLD_MS, MAX_KEY_REPEAT, PointerPhase, Tile, map_tile_point,
  parse_key,
};
use crate::stream::push::{self, GrpcFrames};
use crate::stream::rotation::Rotation;
use crate::stream::sync::{BroadcastPlan, GroupSpec, Member, Skipped, SyncGroup, groups};
use crate::stream::wire::ChannelSink;
use crate::stream::{Geometry, StreamError};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{Manager, State, Webview};

/// The driver for a device id: refuses an unknown or stopped device by name,
/// and proves the console one time for each running instance.
async fn driver(id: &str, devices: &DeviceStore) -> Result<Arc<Driver>, StreamError> {
  let device: Device = devices.get(id).ok_or_else(|| StreamError::UnknownDevice {
    device_id: id.to_string(),
  })?;
  driver_for(&device, devices).await
}

async fn driver_for(device: &Device, devices: &DeviceStore) -> Result<Arc<Driver>, StreamError> {
  let config = devices
    .devices_dir
    .join(format!("{}.avd", device.avd_name))
    .join("config.ini");
  drivers().for_device(device, &config).await
}

/// Keep a device's proof only while its console still answers as that device.
fn settle<T>(device_id: &str, result: Result<T, StreamError>) -> Result<T, StreamError> {
  if matches!(
    result,
    Err(StreamError::WrongDevice { .. } | StreamError::NotRunning { .. })
  ) {
    drivers().forget(device_id);
  }
  result
}

fn source_for(driver: &Driver) -> AdbFrameSource {
  let injector = driver.injector();
  AdbFrameSource::new(
    injector.device_id().to_string(),
    injector.adb().clone(),
    injector.serial().clone(),
  )
}

/// The size of a device's screen as it is turned now.
pub async fn screen_size(device_id: &str, devices: &DeviceStore) -> Result<Geometry, StreamError> {
  let driver = settle(device_id, driver(device_id, devices).await)?;
  geometry_of(&driver).await
}

/// The device's screen size, measured recently enough to trust.
///
/// A cache miss asks gRPC for the rotation, or costs one capture without it,
/// which is the honest price of placing a tap on a device nobody is watching.
/// `wm size` would be free and wrong.
async fn geometry_of(driver: &Driver) -> Result<Geometry, StreamError> {
  let device_id = driver.injector().device_id();
  if let Some(cached) = frames::geometry_cache().get(device_id, frames::GEOMETRY_MAX_AGE) {
    return Ok(cached);
  }
  if let Some(controller) = driver.injector().link().controller().await {
    match controller.rotation().await {
      Ok(rotation) => {
        let turn = push::turn_of(rotation);
        let (width, height) = controller.panel();
        let geometry = match turn {
          Rotation::R0 | Rotation::R180 => Geometry::new(width, height),
          Rotation::R90 | Rotation::R270 => Geometry::new(height, width),
        };
        frames::geometry_cache().put_turned(device_id, geometry, turn);
        return Ok(geometry);
      }
      Err(error) => {
        log::warn!("{error}");
        driver.injector().link().reset().await;
      }
    }
  }
  let bytes = source_for(driver).capture().await?;
  let geometry = frames::png_dimensions(&bytes).ok_or_else(|| {
    StreamError::device(
      device_id,
      "reading the screen size from a frame",
      "the capture was not a PNG",
    )
  })?;
  frames::geometry_cache().put(device_id, geometry);
  Ok(geometry)
}

// ---------------------------------------------------------------------------
// Streaming
// ---------------------------------------------------------------------------

/// The largest picture the webview shows for a stream, in device pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplaySize {
  pub width: u32,
  pub height: u32,
}

/// Start streaming a device's screen to `channel`, and return the stream id.
///
/// Each frame is one raw message on the channel ([`crate::stream::wire`]); a
/// failed capture and the end of the stream are JSON messages on the same
/// channel. A stream already running for the device in the calling window is
/// replaced; another window's stream of it is not. The frames come from gRPC
/// when the emulator has the service, else from adb.
///
/// `fps` defaults to [`DEFAULT_TILE_FPS`]. `display`, when given, is the
/// largest size the webview shows; larger frames are reduced to fit before
/// they are sent.
#[tauri::command]
pub async fn start_device_stream(
  device_id: String,
  fps: Option<f64>,
  display: Option<DisplaySize>,
  channel: Channel<InvokeResponseBody>,
  webview: Webview,
  devices: State<'_, DeviceStore>,
) -> Result<StreamId, String> {
  let app = webview.app_handle().clone();
  let asked = fps.unwrap_or(DEFAULT_TILE_FPS);
  frames::interval_for_fps(asked)?;
  // Under the device's frame rate limit (`crate::eco`).
  let interval = frames::interval_for_fps(crate::eco::fps_for(webview.label(), &device_id, asked))?;
  let driver = settle(&device_id, driver(&device_id, &devices).await)?;
  let port = devices.get(&device_id).map_or(0, |device| device.port);
  let alive: Liveness = {
    let app = app.clone();
    let device_id = device_id.clone();
    Arc::new(move || {
      app
        .state::<DeviceStore>()
        .get(&device_id)
        .is_some_and(|device| device.status.is_active() && device.port == port)
    })
  };
  let feed = match driver.injector().link().controller().await {
    Some(controller) => GrpcFrames::feed(device_id.clone(), controller),
    None => Feed::Pull(Arc::new(source_for(&driver))),
  };
  Ok(streams().start(
    webview.label(),
    &device_id,
    StreamPlan {
      interval,
      max: display.map(|size| Geometry::new(size.width, size.height)),
      feed,
      sink: Arc::new(ChannelSink::new(channel)),
      alive,
    },
  ))
}

/// Stop the calling window's stream of a device.
///
/// Stopping one that is not streaming is an error rather than a silent success,
/// because a UI that thinks it stopped something it did not will leave the tile
/// looking live.
#[tauri::command]
pub async fn stop_device_stream(device_id: String, webview: Webview) -> Result<(), String> {
  if streams().stop(webview.label(), &device_id) {
    Ok(())
  } else {
    Err(
      StreamError::stream_state(format!(
        "{device_id} is not being streamed, so there is nothing to stop."
      ))
      .into(),
    )
  }
}

/// Change a running stream's frame rate.
///
/// Takes effect immediately: a loop asleep on a slow interval is woken rather
/// than left to finish it, which is what makes "focus this tile" feel instant.
#[tauri::command]
pub async fn set_stream_rate(device_id: String, fps: f64, webview: Webview) -> Result<(), String> {
  frames::interval_for_fps(fps)?;
  let interval = frames::interval_for_fps(crate::eco::fps_for(webview.label(), &device_id, fps))?;
  if streams().set_rate(webview.label(), &device_id, interval) {
    Ok(())
  } else {
    Err(
      StreamError::stream_state(format!(
        "{device_id} is not being streamed, so its rate cannot be changed. Start its stream first."
      ))
      .into(),
    )
  }
}

/// Stop every stream of the calling window, returning how many were running.
///
/// A webview that loads (or loads again) cannot read the channels of streams
/// it opened before, so it stops them first. Other windows keep theirs.
#[tauri::command]
pub async fn stop_all_device_streams(webview: Webview) -> Result<usize, String> {
  Ok(streams().stop_window(webview.label()))
}

/// Every stream currently running.
#[tauri::command]
pub async fn list_device_streams() -> Result<Vec<StreamStatus>, String> {
  Ok(streams().list())
}

// ---------------------------------------------------------------------------
// Input
// ---------------------------------------------------------------------------

/// Where a click happened, in the tile the user clicked in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TilePoint {
  /// The tile's size in whatever units the click is in.
  pub tile: Tile,
  pub x: f64,
  pub y: f64,
  /// How the UI fits the frame into the tile. Defaults to `contain`.
  #[serde(default)]
  pub fit: Fit,
}

/// What an injection did, across every device it reached.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputOutcome {
  /// Every device the gesture reached, the driven one first.
  pub delivered: Vec<Injected>,
  /// Devices in the sync group that were deliberately not sent to.
  pub skipped: Vec<Skipped>,
  /// Devices that were sent to and failed. A follower failing does not undo
  /// the gesture on the device the user actually touched.
  pub failures: Vec<InputFailure>,
  /// Where the gesture landed on the driven device.
  pub points: Vec<DevicePoint>,
  /// The screen size the transform used.
  pub geometry: Option<Geometry>,
  /// True when the click was on a letterbox bar rather than on the picture.
  /// The gesture is still sent, clamped onto the nearest edge pixel; a UI that
  /// would rather drop it can.
  pub outside_picture: bool,
}

impl InputOutcome {
  /// The outcome of a gesture that went to one device only.
  fn single(
    done: Injected,
    points: Vec<DevicePoint>,
    geometry: Option<Geometry>,
    inside: bool,
  ) -> Self {
    Self {
      delivered: vec![done],
      skipped: Vec::new(),
      failures: Vec::new(),
      points,
      geometry,
      outside_picture: !inside,
    }
  }
}

/// One device that could not be reached.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputFailure {
  pub device_id: String,
  pub message: String,
}

/// Tap one device's screen: the gesture, on its turn, with its placement.
async fn tap_on(
  driver: &Driver,
  point: DevicePoint,
  hold: u64,
  screen: Geometry,
) -> Result<Injected, StreamError> {
  let mut lane = driver.turn().await;
  let placement = lane.placement(screen).await;
  lane.injector().tap(point, hold, placement).await
}

/// Tap a device, and every device syncing with it.
///
/// The coordinates are in **tile space** and are mapped through the frame's own
/// dimensions, so a rotated device needs no special case: its frames are
/// landscape and so is its coordinate space.
#[tauri::command]
pub async fn send_touch(
  device_id: String,
  at: TilePoint,
  hold_ms: Option<u64>,
  sync_group_id: Option<String>,
  devices: State<'_, DeviceStore>,
) -> Result<InputOutcome, String> {
  let hold = hold_ms.unwrap_or(0).min(MAX_HOLD_MS);
  let leader = settle(&device_id, driver(&device_id, &devices).await)?;
  let geometry = geometry_of(&leader).await?;
  let mapped = map_tile_point(at.tile, geometry, at.fit, at.x, at.y)?;

  let plan = plan_for(
    &device_id,
    sync_group_id.as_deref(),
    &[mapped.point],
    Some(geometry),
    &devices,
  )
  .await?;
  let followers = resolve_followers(&plan, &devices).await;

  let mut outcome = start_outcome(&plan, Some(geometry), mapped.inside);
  let done = settle(
    &device_id,
    tap_on(&leader, mapped.point, hold, geometry).await,
  )?;
  outcome.delivered.push(done);
  let fanned = futures_util::future::join_all(followers.into_iter().map(|resolved| async move {
    match resolved {
      Ok((target, points)) => {
        let point = points.first().copied().unwrap_or(mapped.point);
        let screen = frames::geometry_cache()
          .get(target.injector().device_id(), frames::GEOMETRY_MAX_AGE)
          .unwrap_or(geometry);
        (
          target.injector().device_id().to_string(),
          tap_on(&target, point, hold, screen).await,
        )
      }
      Err((device_id, error)) => (device_id, Err(error)),
    }
  }))
  .await;
  collect(&mut outcome, fanned);
  Ok(outcome)
}

/// Swipe on a device, and every device syncing with it.
#[tauri::command]
pub async fn send_swipe(
  device_id: String,
  from: TilePoint,
  to: TilePoint,
  duration_ms: Option<u64>,
  sync_group_id: Option<String>,
  devices: State<'_, DeviceStore>,
) -> Result<InputOutcome, String> {
  let duration = duration_ms.unwrap_or(300);
  let leader = settle(&device_id, driver(&device_id, &devices).await)?;
  let geometry = geometry_of(&leader).await?;
  let start = map_tile_point(from.tile, geometry, from.fit, from.x, from.y)?;
  let end = map_tile_point(to.tile, geometry, to.fit, to.x, to.y)?;
  let points = [start.point, end.point];

  let plan = plan_for(
    &device_id,
    sync_group_id.as_deref(),
    &points,
    Some(geometry),
    &devices,
  )
  .await?;
  let followers = resolve_followers(&plan, &devices).await;

  let mut outcome = start_outcome(&plan, Some(geometry), start.inside && end.inside);
  let swipe = |target: Arc<Driver>, a: DevicePoint, b: DevicePoint, screen: Geometry| async move {
    let mut lane = target.turn().await;
    let placement = lane.placement(screen).await;
    lane.injector().swipe(a, b, duration, placement).await
  };
  let done = settle(
    &device_id,
    swipe(Arc::clone(&leader), start.point, end.point, geometry).await,
  )?;
  outcome.delivered.push(done);
  let fanned = futures_util::future::join_all(followers.into_iter().map(|resolved| async move {
    match resolved {
      Ok((target, scaled)) => {
        let their_geometry = frames::geometry_cache()
          .get(target.injector().device_id(), frames::GEOMETRY_MAX_AGE)
          .unwrap_or(geometry);
        let a = scaled.first().copied().unwrap_or(start.point);
        let b = scaled.get(1).copied().unwrap_or(end.point);
        let id = target.injector().device_id().to_string();
        (id, swipe(target, a, b, their_geometry).await)
      }
      Err((device_id, error)) => (device_id, Err(error)),
    }
  }))
  .await;
  collect(&mut outcome, fanned);
  Ok(outcome)
}

/// One step of a live pointer gesture on one device, and on every device
/// syncing with it when `sync_group_id` is given.
///
/// The device screen sends each step as it happens: down when the pointer
/// goes down, a move for each move, up when it lifts. So a drag and a long
/// press reach the device while the pointer moves, not after release.
///
/// `finger` names one finger of a multi-touch gesture, 0 when not given.
/// A finger other than 0 needs the emulator's gRPC service. Fingers stay
/// down until their own up, so game controls can hold several at once.
#[tauri::command]
pub async fn send_pointer(
  device_id: String,
  phase: PointerPhase,
  at: TilePoint,
  finger: Option<u32>,
  sync_group_id: Option<String>,
  devices: State<'_, DeviceStore>,
) -> Result<InputOutcome, String> {
  let finger = finger.unwrap_or(0);
  let leader = settle(&device_id, driver(&device_id, &devices).await)?;
  let geometry = geometry_of(&leader).await?;
  let mapped = map_tile_point(at.tile, geometry, at.fit, at.x, at.y)?;
  let step = |target: Arc<Driver>, point: DevicePoint, screen: Geometry| async move {
    let mut lane = target.turn().await;
    let placement = lane.placement(screen).await;
    lane
      .injector()
      .pointer(phase, point, placement, finger)
      .await
  };
  let Some(group_id) = sync_group_id else {
    let done = settle(
      &device_id,
      step(Arc::clone(&leader), mapped.point, geometry).await,
    )?;
    return Ok(InputOutcome::single(
      done,
      vec![mapped.point],
      Some(geometry),
      mapped.inside,
    ));
  };

  let plan = plan_for(
    &device_id,
    Some(&group_id),
    &[mapped.point],
    Some(geometry),
    &devices,
  )
  .await?;
  let followers = resolve_followers(&plan, &devices).await;
  let mut outcome = start_outcome(&plan, Some(geometry), mapped.inside);
  let done = settle(
    &device_id,
    step(Arc::clone(&leader), mapped.point, geometry).await,
  )?;
  outcome.delivered.push(done);
  let fanned = futures_util::future::join_all(followers.into_iter().map(|resolved| async move {
    match resolved {
      Ok((target, points)) => {
        let point = points.first().copied().unwrap_or(mapped.point);
        let screen = frames::geometry_cache()
          .get(target.injector().device_id(), frames::GEOMETRY_MAX_AGE)
          .unwrap_or(geometry);
        let id = target.injector().device_id().to_string();
        (id, step(target, point, screen).await)
      }
      Err((device_id, error)) => (device_id, Err(error)),
    }
  }))
  .await;
  collect(&mut outcome, fanned);
  Ok(outcome)
}

/// Scroll a device as a wheel does: the content moves from `from` to `to`
/// and stops there.
#[tauri::command]
pub async fn send_scroll(
  device_id: String,
  from: TilePoint,
  to: TilePoint,
  devices: State<'_, DeviceStore>,
) -> Result<InputOutcome, String> {
  let target = settle(&device_id, driver(&device_id, &devices).await)?;
  let geometry = geometry_of(&target).await?;
  let start = map_tile_point(from.tile, geometry, from.fit, from.x, from.y)?;
  let end = map_tile_point(to.tile, geometry, to.fit, to.x, to.y)?;
  let mut lane = target.turn().await;
  let placement = lane.placement(geometry).await;
  let done = settle(
    &device_id,
    lane
      .injector()
      .scroll(start.point, end.point, placement)
      .await,
  )?;
  Ok(InputOutcome::single(
    done,
    vec![start.point, end.point],
    Some(geometry),
    start.inside,
  ))
}

/// Press a key on a device, and every device syncing with it.
///
/// `adb shell input keyevent` only, and that is measured rather than assumed:
/// the console's `event send` takes Linux input codes, and even the correct
/// `EV_KEY:KEY_HOME:1` answered `OK` while leaving the foreground app exactly
/// where it was.
///
/// `times` presses the key that many times in one process (at most
/// [`MAX_KEY_REPEAT`]), which is how a held key repeats.
///
/// A key press has no coordinates, so a sync group set to require matching
/// screens still broadcasts it: there is nothing to mismatch.
#[tauri::command]
pub async fn send_key(
  device_id: String,
  key: String,
  long_press: Option<bool>,
  times: Option<u32>,
  sync_group_id: Option<String>,
  devices: State<'_, DeviceStore>,
) -> Result<InputOutcome, String> {
  let key = parse_key(&key)?;
  let long_press = long_press.unwrap_or(false);
  let times = times.unwrap_or(1).clamp(1, MAX_KEY_REPEAT);
  let leader = settle(&device_id, driver(&device_id, &devices).await)?;

  let plan = plan_for(&device_id, sync_group_id.as_deref(), &[], None, &devices).await?;
  let followers = resolve_followers(&plan, &devices).await;

  let mut outcome = start_outcome(&plan, None, true);
  let press = |target: Arc<Driver>| {
    let key = key.clone();
    async move {
      let lane = target.turn().await;
      lane.injector().key(&key, long_press, times).await
    }
  };
  let done = settle(&device_id, press(Arc::clone(&leader)).await)?;
  outcome.delivered.push(done);
  let fanned = futures_util::future::join_all(followers.into_iter().map(|resolved| async move {
    match resolved {
      Ok((target, _)) => {
        let id = target.injector().device_id().to_string();
        (id, press(target).await)
      }
      Err((device_id, error)) => (device_id, Err(error)),
    }
  }))
  .await;
  collect(&mut outcome, fanned);
  Ok(outcome)
}

/// Type text on a device, and every device syncing with it.
///
/// With a hardware keyboard the emulator console types it, any character.
/// Without one, adb types printable ASCII, cut where `input text` would
/// rewrite it ([`crate::stream::input::adb_text_script`]); other characters
/// are refused with the way out.
#[tauri::command]
pub async fn send_text(
  device_id: String,
  text: String,
  sync_group_id: Option<String>,
  devices: State<'_, DeviceStore>,
) -> Result<InputOutcome, String> {
  let leader = settle(&device_id, driver(&device_id, &devices).await)?;

  let plan = plan_for(&device_id, sync_group_id.as_deref(), &[], None, &devices).await?;
  let followers = resolve_followers(&plan, &devices).await;

  let mut outcome = start_outcome(&plan, None, true);
  let write = |target: Arc<Driver>| {
    let text = text.clone();
    async move {
      let lane = target.turn().await;
      lane.injector().text(&text).await
    }
  };
  let done = settle(&device_id, write(Arc::clone(&leader)).await)?;
  outcome.delivered.push(done);
  let fanned = futures_util::future::join_all(followers.into_iter().map(|resolved| async move {
    match resolved {
      Ok((target, _)) => {
        let id = target.injector().device_id().to_string();
        (id, write(target).await)
      }
      Err((device_id, error)) => (device_id, Err(error)),
    }
  }))
  .await;
  collect(&mut outcome, fanned);
  Ok(outcome)
}

/// Work out who a gesture goes to.
///
/// With no group this is just the driven device. With one, the group's policy
/// decides whether coordinates are rescaled per device or the whole broadcast
/// is refused.
async fn plan_for(
  device_id: &str,
  sync_group_id: Option<&str>,
  points: &[DevicePoint],
  geometry: Option<Geometry>,
  devices: &DeviceStore,
) -> Result<BroadcastPlan, StreamError> {
  let Some(group_id) = sync_group_id else {
    return Ok(BroadcastPlan {
      leader: crate::stream::sync::PlannedTarget {
        device_id: device_id.to_string(),
        points: points.to_vec(),
        scaled: false,
      },
      followers: Vec::new(),
      skipped: Vec::new(),
    });
  };
  let group = groups().get(group_id).ok_or_else(|| {
    StreamError::sync(format!(
      "There is no sync group called {group_id:?}; it may have been deleted."
    ))
  })?;
  require_leader(&group, device_id)?;
  let members: Vec<Member> = group
    .follower_ids
    .iter()
    .filter(|id| devices.get(id).is_some())
    .map(|id| Member {
      device_id: id.clone(),
      geometry: frames::geometry_cache().get(id, frames::GEOMETRY_MAX_AGE),
    })
    .collect();
  crate::stream::sync::plan_broadcast(&group, points, geometry, &members)
}

/// Only the group's leader may drive it. Pure, so the refusal is testable.
///
/// Driving a follower would rescale every point *from that follower's* screen,
/// which is not what the group describes, and it would make which device you
/// clicked change where everyone else is tapped. Changing the leader is one
/// `update_sync_group` away, so the refusal names it.
fn require_leader(group: &SyncGroup, device_id: &str) -> Result<(), StreamError> {
  if group.leader_id == device_id {
    return Ok(());
  }
  Err(StreamError::sync(format!(
    "{device_id} is not the leader of {}. Drive {} to sync the group, or make {device_id} its \
     leader first.",
    group.name, group.leader_id
  )))
}

type ResolvedFollower = Result<(Arc<Driver>, Vec<DevicePoint>), (String, StreamError)>;

/// Resolve every follower concurrently.
///
/// Concurrently because a follower that has no driver yet costs a console
/// round trip to prove its serial, and twenty of those in a row would put a
/// second between the user's click and the last device feeling it.
async fn resolve_followers(plan: &BroadcastPlan, devices: &DeviceStore) -> Vec<ResolvedFollower> {
  let wanted: Vec<(String, Vec<DevicePoint>)> = plan
    .followers
    .iter()
    .map(|target| (target.device_id.clone(), target.points.clone()))
    .collect();
  futures_util::future::join_all(wanted.into_iter().map(|(device_id, points)| {
    let record = devices.get(&device_id);
    async move {
      let Some(record) = record else {
        return Err((device_id.clone(), StreamError::UnknownDevice { device_id }));
      };
      match settle(&device_id, driver_for(&record, devices).await) {
        Ok(target) => Ok((target, points)),
        Err(error) => Err((device_id, error)),
      }
    }
  }))
  .await
}

fn start_outcome(plan: &BroadcastPlan, geometry: Option<Geometry>, inside: bool) -> InputOutcome {
  InputOutcome {
    delivered: Vec::new(),
    skipped: plan.skipped.clone(),
    failures: Vec::new(),
    points: plan.leader.points.clone(),
    geometry,
    outside_picture: !inside,
  }
}

/// Fold the fanout results in, keeping failures per device.
///
/// A follower that failed does **not** fail the call: the gesture already
/// happened on the device the user touched, and reporting the whole thing as an
/// error would tell them a lie about their own tap.
fn collect(outcome: &mut InputOutcome, results: Vec<(String, Result<Injected, StreamError>)>) {
  for (device_id, result) in results {
    match result {
      Ok(done) => outcome.delivered.push(done),
      Err(error) => outcome.failures.push(InputFailure {
        device_id,
        message: error.to_string(),
      }),
    }
  }
}

// ---------------------------------------------------------------------------
// Sync groups
// ---------------------------------------------------------------------------

/// Point the group store at its file. Idempotent, so every command may call it.
fn attach_groups(devices: &DeviceStore) {
  if let Some(warning) = groups().attach(devices.devices_dir.join("sync-groups.json")) {
    log::error!("{warning}");
  }
}

/// Drop every group reference to a device this fleet no longer has.
///
/// Deleting a device happens in `commands::device`, which this module does not
/// own and cannot hook, so the group list heals itself against the live catalog
/// instead. Without it a group would keep a deleted leader forever — unusable
/// and undeletable-looking — or fan every gesture out to an id that no longer
/// resolves and report a failure each time.
fn prune_groups(devices: &DeviceStore) {
  let known = devices
    .list()
    .into_iter()
    .map(|device| device.id)
    .collect::<std::collections::BTreeSet<String>>();
  match groups().retain_devices(&known) {
    Ok(0) => {}
    Ok(pruned) => log::info!("pruned {pruned} sync group(s) that named a deleted device"),
    Err(error) => log::error!("{error}"),
  }
}

/// Create a sync group: one leader and the devices that copy it.
#[tauri::command]
pub async fn create_sync_group(
  spec: GroupSpec,
  devices: State<'_, DeviceStore>,
) -> Result<SyncGroup, String> {
  attach_groups(&devices);
  require_known_devices(&spec, &devices)?;
  Ok(groups().create(&spec, chrono::Utc::now().to_rfc3339())?)
}

/// Replace a group's name, leader, members and policy.
///
/// Removing a follower here is how a device is detached. Its pause is cleared
/// with it, so adding it back later does not silently do nothing.
#[tauri::command]
pub async fn update_sync_group(
  group_id: String,
  spec: GroupSpec,
  devices: State<'_, DeviceStore>,
) -> Result<SyncGroup, String> {
  attach_groups(&devices);
  require_known_devices(&spec, &devices)?;
  Ok(groups().update(&group_id, &spec)?)
}

/// Delete a sync group. The devices themselves are untouched.
#[tauri::command]
pub async fn delete_sync_group(
  group_id: String,
  devices: State<'_, DeviceStore>,
) -> Result<(), String> {
  attach_groups(&devices);
  Ok(groups().delete(&group_id)?)
}

/// Every sync group.
///
/// Groups naming a device this fleet no longer has are pruned first, so the
/// list the UI shows is always one it can act on.
#[tauri::command]
pub async fn list_sync_groups(devices: State<'_, DeviceStore>) -> Result<Vec<SyncGroup>, String> {
  attach_groups(&devices);
  prune_groups(&devices);
  Ok(groups().list())
}

/// Pause or resume a whole group, or one device inside it.
///
/// With no `device_id` the whole group is paused: the device being driven still
/// responds, but nothing is fanned out. With one, that member alone stops
/// receiving while staying in the group — which is the difference between
/// pausing and detaching.
#[tauri::command]
pub async fn set_sync_enabled(
  group_id: String,
  enabled: bool,
  device_id: Option<String>,
  devices: State<'_, DeviceStore>,
) -> Result<SyncGroup, String> {
  attach_groups(&devices);
  Ok(groups().set_enabled(&group_id, enabled, device_id.as_deref())?)
}

/// Refuse a group that names a device this fleet does not have.
///
/// Caught here rather than at broadcast time: a typo in a leader id would
/// otherwise sit in the group until someone tapped and wondered why nothing
/// happened.
fn require_known_devices(spec: &GroupSpec, devices: &DeviceStore) -> Result<(), StreamError> {
  let mut missing: Vec<String> = Vec::new();
  for id in std::iter::once(&spec.leader_id).chain(spec.follower_ids.iter()) {
    let id = id.trim();
    if !id.is_empty() && devices.get(id).is_none() {
      missing.push(id.to_string());
    }
  }
  if missing.is_empty() {
    return Ok(());
  }
  Err(StreamError::sync(format!(
    "This fleet has no device called {}. Remove it from the group.",
    missing.join(", nor ")
  )))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::device::DeviceStatus;
  use crate::stream::sync::MismatchPolicy;

  /// A `#[tauri::command] pub fn` runs inline on the IPC thread, and a
  /// `screencap` takes about half a second. Only an `async fn` satisfies this
  /// bound, so making any of these synchronous stops the crate compiling.
  #[test]
  fn every_stream_command_is_async() {
    fn assert_async_0<F: std::future::Future>(_: fn() -> F) {}
    fn assert_async_1<A, F: std::future::Future>(_: fn(A) -> F) {}
    fn assert_async_2<A, B, F: std::future::Future>(_: fn(A, B) -> F) {}
    fn assert_async_3<A, B, C, F: std::future::Future>(_: fn(A, B, C) -> F) {}
    fn assert_async_4<A, B, C, D, F: std::future::Future>(_: fn(A, B, C, D) -> F) {}
    fn assert_async_5<A, B, C, D, E, F: std::future::Future>(_: fn(A, B, C, D, E) -> F) {}
    fn assert_async_6<A, B, C, D, E, G, F: std::future::Future>(_: fn(A, B, C, D, E, G) -> F) {}

    assert_async_6(start_device_stream);
    assert_async_2(stop_device_stream);
    assert_async_3(set_stream_rate);
    assert_async_1(stop_all_device_streams);
    assert_async_0(list_device_streams);
    assert_async_5(send_touch);
    assert_async_6(send_swipe);
    assert_async_6(send_key);
    assert_async_6(send_pointer);
    assert_async_4(send_scroll);
    assert_async_4(send_text);
    assert_async_2(create_sync_group);
    assert_async_3(update_sync_group);
    assert_async_2(delete_sync_group);
    assert_async_1(list_sync_groups);
    assert_async_4(set_sync_enabled);
  }

  fn store_with(devices: Vec<Device>) -> (DeviceStore, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = DeviceStore::new(dir.path().to_path_buf());
    for device in devices {
      store.insert(device).expect("insert");
    }
    (store, dir)
  }

  fn running(id: &str, port: u16) -> Device {
    Device {
      id: id.to_string(),
      display_name: format!("Device {id}"),
      avd_name: format!("emufleet_{id}"),
      instance_id: format!("{id}#1"),
      status: DeviceStatus::Running,
      port,
      ..Device::default()
    }
  }

  #[tokio::test]
  async fn an_unknown_device_is_refused_by_name_before_anything_is_spawned() {
    let (store, _dir) = store_with(vec![running("a", 5554)]);
    let error = driver("nope", &store).await.err().expect("unknown");
    assert!(
      matches!(error, StreamError::UnknownDevice { .. }),
      "{error:?}"
    );
    assert!(error.to_string().contains("nope"));
  }

  /// A stopped record carries port 0, and `emulator-0` is not a device. The
  /// refusal has to name the device, not the port.
  #[tokio::test]
  async fn a_stopped_device_is_refused_before_a_serial_is_built() {
    let (store, _dir) = store_with(vec![Device {
      status: DeviceStatus::Stopped,
      port: 0,
      ..running("a", 0)
    }]);
    let error = driver("a", &store).await.err().expect("stopped");
    assert!(matches!(error, StreamError::NotRunning { .. }), "{error:?}");
    assert!(error.to_string().contains("Device a"), "{error}");
    assert!(error.to_string().contains("Start it"), "{error}");
  }

  /// A record left `Running` by a crashed session can still hold a zero port.
  #[tokio::test]
  async fn a_running_record_with_no_port_is_refused_too() {
    let (store, _dir) = store_with(vec![running("a", 0)]);
    assert!(driver("a", &store).await.is_err());
  }

  #[test]
  fn a_group_naming_a_device_this_fleet_does_not_have_is_refused() {
    let (store, _dir) = store_with(vec![running("a", 5554)]);
    let error = require_known_devices(
      &GroupSpec {
        name: "Wave".to_string(),
        leader_id: "a".to_string(),
        follower_ids: vec!["ghost".to_string(), "a".to_string()],
        policy: MismatchPolicy::ScaleToEachDevice,
      },
      &store,
    )
    .expect_err("ghost");
    assert!(error.to_string().contains("ghost"), "{error}");
  }

  #[test]
  fn a_group_of_real_devices_passes_the_membership_check() {
    let (store, _dir) = store_with(vec![running("a", 5554), running("b", 5556)]);
    assert!(
      require_known_devices(
        &GroupSpec {
          name: "Wave".to_string(),
          leader_id: "a".to_string(),
          follower_ids: vec!["b".to_string()],
          policy: MismatchPolicy::ScaleToEachDevice,
        },
        &store,
      )
      .is_ok()
    );
  }

  #[tokio::test]
  async fn without_a_group_a_gesture_goes_to_exactly_one_device() {
    let (store, _dir) = store_with(vec![running("a", 5554)]);
    let plan = plan_for(
      "a",
      None,
      &[DevicePoint::new(10, 20)],
      Some(Geometry::new(1080, 2424)),
      &store,
    )
    .await
    .expect("planned");
    assert_eq!(plan.leader.device_id, "a");
    assert_eq!(plan.leader.points, vec![DevicePoint::new(10, 20)]);
    assert!(plan.followers.is_empty());
    assert!(plan.skipped.is_empty());
  }

  #[tokio::test]
  async fn a_group_that_no_longer_exists_is_refused_with_the_id() {
    let (store, _dir) = store_with(vec![running("a", 5554)]);
    let error = plan_for("a", Some("ghost-group"), &[], None, &store)
      .await
      .expect_err("no such group");
    assert!(error.to_string().contains("ghost-group"), "{error}");
  }

  /// Driving a follower would scale from the wrong screen, so it is refused
  /// with the name of the device to drive instead.
  #[test]
  fn only_the_leader_of_a_group_can_drive_it() {
    let group = SyncGroup {
      id: "g1".to_string(),
      name: "Wave 1".to_string(),
      leader_id: "a".to_string(),
      follower_ids: vec!["b".to_string()],
      enabled: true,
      paused_ids: Vec::new(),
      policy: MismatchPolicy::ScaleToEachDevice,
      created_at: "now".to_string(),
    };
    assert!(require_leader(&group, "a").is_ok());

    let message = require_leader(&group, "b")
      .expect_err("b is a follower")
      .to_string();
    assert!(message.contains("not the leader"), "{message}");
    assert!(message.contains("Wave 1"), "{message}");
    assert!(message.contains("Drive a"), "{message}");

    // A device that is not in the group at all is refused the same way.
    assert!(require_leader(&group, "stranger").is_err());
  }

  #[test]
  fn a_tile_point_decodes_from_what_the_frontend_sends() {
    let point: TilePoint =
      serde_json::from_str(r#"{"tile":{"width":320,"height":720},"x":160,"y":360,"fit":"cover"}"#)
        .expect("decode");
    assert_eq!(
      point.tile,
      Tile {
        width: 320.0,
        height: 720.0
      }
    );
    assert_eq!(point.fit, Fit::Cover);
    // `fit` is optional and defaults to the letterboxed view a grid uses.
    let defaulted: TilePoint =
      serde_json::from_str(r#"{"tile":{"width":10,"height":10},"x":1,"y":2}"#).expect("decode");
    assert_eq!(defaulted.fit, Fit::Contain);
  }

  #[test]
  fn an_outcome_serialises_with_everything_a_tile_needs_to_show() {
    let mut outcome = InputOutcome {
      delivered: Vec::new(),
      skipped: vec![Skipped {
        device_id: "paused".to_string(),
        reason: "This device is paused in the group.".to_string(),
      }],
      failures: Vec::new(),
      points: vec![DevicePoint::new(5, 6)],
      geometry: Some(Geometry::new(1080, 2424)),
      outside_picture: true,
    };
    collect(
      &mut outcome,
      vec![(
        "b".to_string(),
        Err(StreamError::device("b", "input tap", "device offline")),
      )],
    );
    let json = serde_json::to_value(&outcome).expect("encode");
    assert_eq!(json["skipped"][0]["deviceId"], "paused");
    assert_eq!(json["failures"][0]["deviceId"], "b");
    assert!(
      json["failures"][0]["message"]
        .as_str()
        .expect("message")
        .contains("device offline")
    );
    assert_eq!(json["points"][0]["x"], 5);
    assert_eq!(json["geometry"]["width"], 1080);
    assert_eq!(json["outsidePicture"], true);
  }

  /// A follower failing must not be reported as the whole gesture failing: the
  /// device the user touched already moved.
  #[test]
  fn a_follower_failure_is_recorded_beside_the_deliveries_not_instead_of_them() {
    let mut outcome = InputOutcome {
      delivered: vec![Injected {
        device_id: "a".to_string(),
        path: crate::stream::InputPath::Console,
        fell_back: false,
        note: None,
      }],
      skipped: Vec::new(),
      failures: Vec::new(),
      points: Vec::new(),
      geometry: None,
      outside_picture: false,
    };
    collect(
      &mut outcome,
      vec![
        (
          "b".to_string(),
          Ok(Injected {
            device_id: "b".to_string(),
            path: crate::stream::InputPath::Adb,
            fell_back: true,
            note: None,
          }),
        ),
        (
          "c".to_string(),
          Err(StreamError::device("c", "input tap", "gone")),
        ),
      ],
    );
    assert_eq!(outcome.delivered.len(), 2);
    assert_eq!(outcome.failures.len(), 1);
    assert_eq!(outcome.failures[0].device_id, "c");
  }
}
