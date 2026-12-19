//! Screen rotation, and folding for foldables.
//!
//! # `rotate` takes no argument
//!
//! `help rotate` says, in full: `rotate the screen clockwise by 90 degrees`.
//! There is no `rotate <degrees>` and no absolute orientation verb. Passing one
//! anyway is worse than useless — `rotate 90` answers `OK` and rotates by
//! exactly the same 90 degrees it would have without the argument, so a caller
//! who writes `rotate 180` gets a quarter turn and a success.
//!
//! So an absolute orientation has to be *built*: read where the device is, work
//! out how many quarter turns are needed, and send that many. [`plan_rotation`]
//! is that arithmetic, and it is pure.
//!
//! # Where the device is, is readable
//!
//! The `orientation` sensor tracks `rotate`. Measured over a full cycle on a
//! live device, reading `sensor get orientation` between each `rotate`:
//!
//! ```text
//! step 0 | orientation = 0:0:0
//! step 1 | orientation = 0:0:-1.5708
//! step 2 | orientation = -0:0:-3.14159
//! step 3 | orientation = 0:0:1.5708
//! step 4 | orientation = 0:0:0
//! ```
//!
//! The third value — roll, in radians — steps by −π/2 each time and wraps.
//! [`rotation_from_roll`] inverts that.
//!
//! `settings get system user_rotation` was measured across the same cycle and
//! stayed `0` throughout, so it is *not* a usable read-back and nothing here
//! uses it.
//!
//! # The sensor turns; the screen may not
//!
//! The sensor tells where the device faces, not what the guest shows. With
//! auto-rotate off, or with an app that keeps one orientation, the screen
//! stays where it was. Every rotation reply therefore also carries what the
//! guest screen shows, read with adb in [`screen`], and says why the screen
//! did not follow when it did not.
//!
//! # The `fold` hazard, and why folding is gated
//!
//! `fold` and `unfold` on a non-foldable return **nothing at all**. Not `OK`,
//! not `KO:`. Captured over raw TCP, with the connection still healthy
//! afterwards:
//!
//! ```text
//! --- fold ---    b''
//! --- unfold ---  b''
//! --- rotate ---  b'OK\r\n'
//! ```
//!
//! The console protocol is framed by an `OK`/`KO:` terminator, so a reply that
//! never comes is not a refusal — it is a read that blocks until the deadline.
//! At the pool's default that is 30 seconds of a spinning button, and because
//! [`crate::console::ConsoleError::is_transport`] counts a timeout as a broken
//! stream, the device's pooled connection is then thrown away too. One press of
//! a control the user should never have been offered costs half a minute and a
//! reconnect.
//!
//! Hence [`is_foldable`]: a device is foldable when `sensor status` reports a
//! `hinge-angle*` sensor as **enabled**. On a phone every hinge sensor reads
//! `disabled.`, and `sensor get hinge-angle0` answers
//! `KO: 'hinge-angle0' sensor is disabled.` That check is a normal, framed
//! round trip, so it is safe where `fold` is not.
//!
//! `posture` does not share the hazard — it answers `KO: Failed to set posture`
//! on a non-foldable — but it is gated the same way, because a refusal the user
//! cannot act on is still a bad answer.
//!
//! # Posture reads back through the hinge
//!
//! No console verb reports a posture. Every fold, unfold and posture write
//! ends with a read of the hinge angles, and [`hinge`] names the posture from
//! the AVD's own table.

pub mod hinge;
pub mod screen;

use crate::adb::AdbError;
use crate::console::verb::Posture;
use crate::console::{ConsoleError, ConsoleErrorKind, ConsoleTarget, Verb, pool};
use crate::widgets::sensors::{self, SensorInfo};
use hinge::{HingeAngle, PostureState, PostureTable};
use screen::Screen;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// A quarter-turn deadline.
///
/// Far below the pool's 30-second default, and the second line of defence
/// behind [`is_foldable`]: if a device somehow accepts `fold` and then goes
/// quiet, the user waits four seconds rather than half a minute. Every verb
/// here is a local, instant operation, so a slow one means something is wrong
/// rather than something is large.
const POSTURE_TIMEOUT: Duration = Duration::from_secs(4);

/// One of the four screen orientations, as quarter turns clockwise from the
/// device's natural portrait.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Rotation {
  Portrait,
  Landscape,
  ReversePortrait,
  ReverseLandscape,
}

impl Rotation {
  /// Quarter turns clockwise from portrait, `0..=3`.
  pub fn index(self) -> u8 {
    match self {
      Self::Portrait => 0,
      Self::Landscape => 1,
      Self::ReversePortrait => 2,
      Self::ReverseLandscape => 3,
    }
  }

  /// The rotation `index` quarter turns clockwise from portrait. Wraps.
  pub fn from_index(index: i64) -> Self {
    match index.rem_euclid(4) {
      0 => Self::Portrait,
      1 => Self::Landscape,
      2 => Self::ReversePortrait,
      _ => Self::ReverseLandscape,
    }
  }

  /// The rotation one `rotate` command away.
  pub fn next_clockwise(self) -> Self {
    Self::from_index(i64::from(self.index()) + 1)
  }

  /// Whether the screen is wider than it is tall in this rotation.
  ///
  /// Only `portrait` and `landscape` exist in `config.ini`'s
  /// `hw.initialOrientation`, so this is what maps a live rotation onto the
  /// persistent default.
  pub fn is_landscape(self) -> bool {
    matches!(self, Self::Landscape | Self::ReverseLandscape)
  }
}

/// Where the device faces, as the `orientation` sensor reports it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Facing {
  pub rotation: Rotation,
  /// The raw roll in radians.
  pub roll_radians: f64,
}

/// The device's current rotation, what it was read from, and what the guest
/// screen shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RotationState {
  /// Where the device faces, from the `orientation` sensor.
  pub rotation: Rotation,
  /// The raw roll in radians the `orientation` sensor reported. Kept so a
  /// diagnostics view can show why a rotation was inferred.
  pub roll_radians: f64,
  /// The value `hw.initialOrientation` would need to make this the device's
  /// default at next boot: `portrait` or `landscape`, and nothing else.
  ///
  /// Carried on the reading so the UI can offer "keep this after a restart"
  /// without recomputing the collapse — and so it is obvious that the two
  /// reversed rotations have no persistent form of their own.
  pub persistent_orientation: String,
  /// What the guest screen shows. It can stay behind the device.
  pub screen: Screen,
}

impl RotationState {
  pub fn new(facing: Facing, screen: Screen) -> Self {
    Self {
      rotation: facing.rotation,
      roll_radians: facing.roll_radians,
      persistent_orientation: initial_orientation_value(facing.rotation).to_string(),
      screen,
    }
  }
}

/// Whether a device can fold, and what it accepts if it can.
///
/// Returned alongside the sensor list because every folding control needs all
/// three answers at once, and because the `foldable` flag is what decides
/// whether a Fold button may be *enabled* — see the module docs on why pressing
/// it on a phone is expensive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoldingSupport {
  pub foldable: bool,
  /// The enabled `hinge-angle*` sensors. Empty on a phone.
  pub hinge_sensors: Vec<String>,
  /// The postures the console accepts. Fixed for this emulator build.
  pub postures: Vec<PostureOption>,
}

/// A posture the emulator accepts, for building a picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostureOption {
  pub posture: Posture,
  /// The numeric id the console takes.
  pub id: u8,
}

/// Every posture this emulator accepts.
///
/// Not guessed. `posture` with a missing or unparsable argument answers with
/// its own usage line, captured verbatim (the separators are tabs):
///
/// ```text
/// KO: Usage: "posture <posture_id>" 1: closed  2: half-opened  3: opened  4: flipped  5: tent
/// ```
///
/// and an out-of-range id answers `KO: Posture 99 not supported`, confirming
/// the set is closed at exactly these five. `0` is rejected too, so the
/// `0: unknown` that `hardware-properties.ini` documents for
/// `hw.sensor.posture_list` is not settable from the console.
pub fn supported_postures() -> Vec<PostureOption> {
  [
    (Posture::Closed, 1),
    (Posture::HalfOpened, 2),
    (Posture::Opened, 3),
    (Posture::Flipped, 4),
    (Posture::Tent, 5),
  ]
  .into_iter()
  .map(|(posture, id)| PostureOption { posture, id })
  .collect()
}

/// Turn the `orientation` sensor's roll into a rotation.
///
/// Inverts the measured cycle in the module docs: roll steps by −π/2 per
/// clockwise quarter turn, so the turn count is `-roll / (π/2)` rounded, taken
/// modulo four. Rounding rather than exact matching is deliberate — the
/// emulator reports `-3.14159`, not π, and a device physically tilted by a
/// `sensor set` will not sit exactly on a right angle either.
pub fn rotation_from_roll(roll: f64) -> Rotation {
  if !roll.is_finite() {
    return Rotation::Portrait;
  }
  let quarters = -roll / std::f64::consts::FRAC_PI_2;
  Rotation::from_index(quarters.round() as i64)
}

/// Read a rotation out of an `orientation` reading.
///
/// Roll is the third value; a reading with fewer is not an orientation.
pub fn rotation_from_reading(reading: &sensors::SensorReading) -> Result<Facing, String> {
  let roll = reading.values.get(2).copied().ok_or_else(|| {
    format!(
      "the orientation sensor reported {} value(s); a rotation needs three \
       (azimuth, pitch, roll)",
      reading.values.len()
    )
  })?;
  Ok(Facing {
    rotation: rotation_from_roll(roll),
    roll_radians: roll,
  })
}

/// Everything a folding control needs, derived from the sensor list.
///
/// Pure: the whole decision comes from what `sensor status` already reported,
/// so no extra round trip is needed and the result can be tested without a
/// device.
pub fn folding_support(sensors: &[SensorInfo]) -> FoldingSupport {
  FoldingSupport {
    foldable: is_foldable(sensors),
    hinge_sensors: hinge_sensors(sensors),
    postures: supported_postures(),
  }
}

/// How many `rotate` commands turn `current` into `target`.
///
/// Always `0..=3`, because the only primitive is a clockwise quarter turn;
/// there is no counter-clockwise verb, so three forward turns is how the device
/// goes back one.
pub fn plan_rotation(current: Rotation, target: Rotation) -> u8 {
  let delta = i64::from(target.index()) - i64::from(current.index());
  delta.rem_euclid(4) as u8
}

/// The `hinge-angle*` sensors this device reports as enabled.
///
/// The name prefix is the emulator's own: a live `sensor status` lists
/// `hinge-angle0`, `hinge-angle1` and `hinge-angle2`, all `disabled.` on a
/// phone. `hardware-properties.ini` documents `hw.sensor.hinge.count` as what
/// decides how many exist.
pub fn hinge_sensors(sensors: &[SensorInfo]) -> Vec<String> {
  sensors
    .iter()
    .filter(|sensor| sensor.enabled && sensor.name.starts_with("hinge-angle"))
    .map(|sensor| sensor.name.clone())
    .collect()
}

/// Whether this device can fold.
///
/// The gate in front of every `fold`, `unfold` and `posture` call. See the
/// module docs for why sending `fold` to a device that answers `false` here
/// costs a full deadline and the pooled connection.
pub fn is_foldable(sensors: &[SensorInfo]) -> bool {
  !hinge_sensors(sensors).is_empty()
}

/// The value `hw.initialOrientation` should hold to make a rotation the
/// device's persistent default.
///
/// `hardware-properties.ini` is the authority and constrains it to two values:
///
/// ```text
/// name        = hw.initialOrientation
/// type        = string
/// enum        = portrait, landscape
/// default     = portrait
/// abstract    = Initial screen orientation
/// ```
///
/// So the two reversed rotations have no persistent form; they collapse onto
/// the axis they share. A caller that wants to persist a rotation must say so
/// in its copy rather than implying all four survive a reboot.
///
/// Writing the key is [`crate::avd::ini`]'s job, not this module's.
pub fn initial_orientation_value(rotation: Rotation) -> &'static str {
  if rotation.is_landscape() {
    "landscape"
  } else {
    "portrait"
  }
}

fn refuse(message: String) -> ConsoleError {
  ConsoleError::new(ConsoleErrorKind::Refused, message)
}

/// Read where the device faces from the `orientation` sensor.
async fn read_facing(target: &ConsoleTarget, device: &str) -> Result<Facing, ConsoleError> {
  let reading = sensors::get(target, device, "orientation").await?;
  rotation_from_reading(&reading).map_err(|message| {
    refuse(format!(
      "Could not work out which way {device} is facing: {message}"
    ))
  })
}

/// Read the device's current rotation and what its screen shows.
pub async fn read_rotation(
  target: &ConsoleTarget,
  device: &str,
) -> Result<RotationState, ConsoleError> {
  let facing = read_facing(target, device).await?;
  let screen = screen::look(target.port, facing.rotation).await;
  Ok(RotationState::new(facing, screen))
}

/// Send one `rotate`.
async fn send_rotate(target: &ConsoleTarget, device: &str) -> Result<(), ConsoleError> {
  pool()
    .execute_with(target, &Verb::Rotate, POSTURE_TIMEOUT)
    .await
    .map_err(|error| {
      ConsoleError::new(
        error.kind,
        format!("Could not rotate {device}: {}", error.message),
      )
    })?;
  Ok(())
}

/// Rotate until the device actually reports `wanted`, then return where it is.
///
/// A plain "send N quarter turns" loop is wrong on a real device, and the bug is
/// invisible without checking. Measured, with `orientation`'s roll shown after
/// each step:
///
/// ```text
/// initial                     accel=-8.57617e-07:-9.81:0   orient=-0:0:-3.14159
/// after rotate x1             accel=9.81:-1.90735e-06:0    orient=0:0:1.5708
/// after rotate x2             accel=0:9.81:0               orient=0:0:0
/// after rotate x3             accel=-9.81:-1.90735e-06:0   orient=0:0:-1.5708
/// --- force acceleration ---
/// set accel 1.5:2.5:3.5       accel=1.5:2.5:3.5            orient=0:0:-1.5708
/// rotate after forcing accel  accel=-9.81:-1.90735e-06:0   orient=0:0:-1.5708
/// rotate again                accel=-8.57617e-07:-9.81:0   orient=-0:0:-3.14159
/// ```
///
/// `rotate` drives the emulator's physical model, and `orientation` is derived
/// from it — so a `sensor set acceleration` desynchronises the two, and the
/// **next `rotate` is swallowed**: it spends itself restoring the accelerometer
/// to the vector the current rotation implies, and the screen does not turn.
/// The rotate after that behaves normally.
///
/// A blind count therefore lands one short of the target and reports success,
/// which is exactly what a real run of this code did before this loop existed.
/// Converging on a read-back value absorbs a swallowed turn instead, and costs
/// nothing when none happens.
async fn converge(
  target: &ConsoleTarget,
  device: &str,
  wanted: Rotation,
) -> Result<Facing, ConsoleError> {
  // Four turns is a full circle; the budget is double that so one swallowed
  // rotate per turn is still absorbed, and a device that never moves is
  // reported rather than looped on forever.
  const MAX_ROTATES: u8 = 8;
  let mut facing = read_facing(target, device).await?;
  let needed = plan_rotation(facing.rotation, wanted);
  let mut sent = 0u8;
  while facing.rotation != wanted {
    if sent >= MAX_ROTATES {
      return Err(refuse(format!(
        "{device} would not turn to {wanted:?}. It needed {needed} quarter \
         turn(s) but is still reporting {:?} after {sent} rotate commands, so \
         the emulator is ignoring them.",
        facing.rotation
      )));
    }
    send_rotate(target, device).await?;
    sent += 1;
    facing = read_facing(target, device).await?;
  }
  Ok(facing)
}

/// Converge on `wanted`, then wait for the guest screen.
async fn turn_to(
  target: &ConsoleTarget,
  device: &str,
  wanted: Rotation,
) -> Result<RotationState, ConsoleError> {
  let facing = converge(target, device, wanted).await?;
  let screen = screen::settle(target.port, facing.rotation).await;
  Ok(RotationState::new(facing, screen))
}

/// Turn the device one quarter turn clockwise.
///
/// Converges rather than firing one command blind, so a rotate the emulator
/// swallows (see [`converge`]) still results in one visible quarter turn.
pub async fn rotate_once(
  target: &ConsoleTarget,
  device: &str,
) -> Result<RotationState, ConsoleError> {
  let current = read_facing(target, device).await?;
  turn_to(target, device, current.rotation.next_clockwise()).await
}

/// Put the device into an absolute orientation.
///
/// Built out of quarter turns, because the emulator has no absolute verb, and
/// verified after each one. The returned state is what the device actually
/// reports, not what was asked for.
pub async fn set_rotation(
  target: &ConsoleTarget,
  device: &str,
  target_rotation: Rotation,
) -> Result<RotationState, ConsoleError> {
  turn_to(target, device, target_rotation).await
}

/// What one follow step saw, and the turn it made.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Followed {
  /// The orientation the guest screen draws for. `None` when the guest did
  /// not answer.
  pub shows: Option<Rotation>,
  /// The device after the turn, when this step turned it.
  pub turned: Option<RotationState>,
}

/// Whether a follow step turns the device. Only a screen that changed since
/// the last step (`seen`) and that faces another way than the device does.
/// A screen that did not change is left alone, so a turn the user asked for
/// on a locked screen stays. Pure.
pub fn follow_turn(seen: Option<Rotation>, shows: Rotation, facing: Rotation) -> bool {
  seen != Some(shows) && shows != facing
}

/// Turn the device to the way its screen draws, when the screen turned by
/// itself.
///
/// An app can turn the guest screen with no turn of the device: a game that
/// runs only in landscape. The picture then lies on its side, and a tap lands
/// in the wrong place for the user. One read of the guest says what it shows;
/// [`follow_turn`] decides; a turn goes through [`turn_to`], as a user turn
/// does, so the picture, the touch map and the sensor agree again.
pub async fn follow_screen(
  target: &ConsoleTarget,
  device: &str,
  seen: Option<Rotation>,
) -> Result<Followed, ConsoleError> {
  let Ok(guest) = screen::read_guest(target.port).await else {
    return Ok(Followed {
      shows: None,
      turned: None,
    });
  };
  if seen == Some(guest.shows) {
    return Ok(Followed {
      shows: Some(guest.shows),
      turned: None,
    });
  }
  let facing = read_facing(target, device).await?;
  let turned = if follow_turn(seen, guest.shows, facing.rotation) {
    Some(turn_to(target, device, guest.shows).await?)
  } else {
    None
  };
  Ok(Followed {
    shows: Some(guest.shows),
    turned,
  })
}

/// An adb failure, in the error shape every command here returns.
fn from_adb(device: &str, action: &str, error: AdbError) -> ConsoleError {
  let kind = match error {
    AdbError::NoSdk | AdbError::Launch(_) | AdbError::NotReady { .. } | AdbError::Serial(_) => {
      ConsoleErrorKind::Unreachable
    }
    _ => ConsoleErrorKind::Refused,
  };
  ConsoleError::new(kind, format!("Could not {action} on {device}: {error}"))
}

/// Turn on auto-rotate in the guest, then report the rotation.
///
/// Only on request. Auto-rotate is a guest setting the user chose, so a turn
/// never changes it on its own; [`screen::HoldReason::AutoRotateOff`] tells the
/// UI to offer this.
pub async fn enable_auto_rotate(
  target: &ConsoleTarget,
  device: &str,
  avd_name: &str,
) -> Result<RotationState, ConsoleError> {
  screen::turn_on_auto_rotate(target.port, avd_name)
    .await
    .map_err(|error| from_adb(device, "turn on auto-rotate", error))?;
  let facing = read_facing(target, device).await?;
  let screen = screen::settle(target.port, facing.rotation).await;
  Ok(RotationState::new(facing, screen))
}

/// The hinge sensors on a device, or a refusal naming why it cannot fold.
async fn require_foldable(
  target: &ConsoleTarget,
  device: &str,
  action: &str,
) -> Result<Vec<String>, ConsoleError> {
  let overview = sensors::list(target, device).await?;
  let support = folding_support(&overview.sensors);
  if !support.foldable {
    return Err(refuse(format!(
      "{device} is not a foldable, so it cannot {action}. Its hinge sensor is \
       switched off, which is what the emulator uses to decide. A foldable \
       needs hw.sensor.hinge and hw.sensor.hinge.count set in its config.ini \
       before it boots."
    )));
  }
  Ok(support.hinge_sensors)
}

/// Read each hinge angle, and name the posture from `table`.
async fn read_hinges(
  target: &ConsoleTarget,
  device: &str,
  hinge_sensors: &[String],
  table: &PostureTable,
) -> Result<PostureState, ConsoleError> {
  let mut hinges = Vec::with_capacity(hinge_sensors.len());
  for name in hinge_sensors {
    let reading = sensors::get(target, device, name).await?;
    let degrees = reading
      .values
      .first()
      .copied()
      .ok_or_else(|| refuse(format!("{device} reported no angle for its {name} sensor.")))?;
    hinges.push(HingeAngle {
      name: name.clone(),
      degrees,
    });
  }
  let angles: Vec<f64> = hinges.iter().map(|hinge| hinge.degrees).collect();
  Ok(PostureState {
    posture: table.posture_for(&angles),
    hinges,
  })
}

/// Read the device's posture. A phone has no hinge and reads as no posture.
pub async fn read_posture(
  target: &ConsoleTarget,
  device: &str,
  table: &PostureTable,
) -> Result<PostureState, ConsoleError> {
  let overview = sensors::list(target, device).await?;
  read_hinges(target, device, &hinge_sensors(&overview.sensors), table).await
}

/// Fold the device, then read the hinge back.
///
/// Gated: see the module docs. On a non-foldable this returns a refusal
/// immediately rather than sending a command that would never be answered.
pub async fn fold(
  target: &ConsoleTarget,
  device: &str,
  table: &PostureTable,
) -> Result<PostureState, ConsoleError> {
  let hinge_sensors = require_foldable(target, device, "fold").await?;
  send_fold(target, device, &Verb::Fold, "fold").await?;
  read_hinges(target, device, &hinge_sensors, table).await
}

/// Unfold the device, then read the hinge back.
pub async fn unfold(
  target: &ConsoleTarget,
  device: &str,
  table: &PostureTable,
) -> Result<PostureState, ConsoleError> {
  let hinge_sensors = require_foldable(target, device, "unfold").await?;
  send_fold(target, device, &Verb::Unfold, "unfold").await?;
  read_hinges(target, device, &hinge_sensors, table).await
}

/// Send `fold`/`unfold` and translate the silence these two can produce.
///
/// Even behind the hinge gate, a timeout here is the documented failure shape
/// rather than a generic one, so it is named as such: the device accepted the
/// command and said nothing, which is exactly what a non-foldable does.
async fn send_fold(
  target: &ConsoleTarget,
  device: &str,
  verb: &Verb,
  action: &str,
) -> Result<(), ConsoleError> {
  match pool().execute_with(target, verb, POSTURE_TIMEOUT).await {
    Ok(_) => Ok(()),
    Err(error) if error.kind == ConsoleErrorKind::Timeout => Err(ConsoleError::new(
      ConsoleErrorKind::Refused,
      format!(
        "{device} did not answer the {action} command. The emulator stays \
         silent instead of refusing when a device has no working hinge, so \
         this device most likely cannot {action} even though it reports a \
         hinge sensor."
      ),
    )),
    Err(error) => Err(ConsoleError::new(
      error.kind,
      format!("Could not {action} {device}: {}", error.message),
    )),
  }
}

/// Put a foldable into a named posture, then read the hinge back.
///
/// Unlike `fold`, this one does answer on a phone — `KO: Failed to set posture`
/// — but it is gated the same way so the user gets a sentence explaining the
/// device instead of the emulator's four-word refusal.
pub async fn set_posture(
  target: &ConsoleTarget,
  device: &str,
  posture: Posture,
  table: &PostureTable,
) -> Result<PostureState, ConsoleError> {
  let hinge_sensors = require_foldable(target, device, "change posture").await?;
  pool()
    .execute_with(target, &Verb::SetPosture { posture }, POSTURE_TIMEOUT)
    .await
    .map_err(|error| {
      ConsoleError::new(
        error.kind,
        format!("Could not set the posture on {device}: {}", error.message),
      )
    })?;
  read_hinges(target, device, &hinge_sensors, table).await
}

#[cfg(test)]
mod tests {
  #[test]
  fn a_screen_is_followed_only_when_it_turned_by_itself() {
    use super::follow_turn;
    use Rotation::{Landscape, Portrait, ReverseLandscape};
    assert!(
      follow_turn(None, ReverseLandscape, Portrait),
      "a game in landscape on a portrait device is followed at the first look"
    );
    assert!(follow_turn(Some(Portrait), Landscape, Portrait));
    assert!(
      !follow_turn(Some(Portrait), Portrait, Landscape),
      "a user turn on a locked screen stays"
    );
    assert!(!follow_turn(None, Portrait, Portrait), "nothing to turn");
  }

  use super::screen::{HoldReason, Screen};
  use super::{
    Rotation, RotationState, hinge_sensors, initial_orientation_value, is_foldable, plan_rotation,
    rotation_from_reading, rotation_from_roll, supported_postures,
  };
  use crate::console::verb::Posture;
  use crate::widgets::sensors::{SensorInfo, SensorReading};
  use std::f64::consts::{FRAC_PI_2, PI};

  fn reading(values: Vec<f64>) -> SensorReading {
    SensorReading {
      name: "orientation".to_string(),
      values,
    }
  }

  fn sensor(name: &str, enabled: bool) -> SensorInfo {
    SensorInfo {
      profile: crate::widgets::sensors::profile(name),
      name: name.to_string(),
      enabled,
    }
  }

  /// The roll the `orientation` sensor printed at each step of a full measured
  /// `rotate` cycle, as the **text** the emulator sent.
  ///
  /// Kept as strings on purpose. These are captured output, not chosen
  /// approximations of π, and parsing them here is what the parser does with
  /// them in production — writing `FRAC_PI_2` instead would assert against a
  /// value the emulator never sends.
  const LIVE_ROLL_CYCLE: [(&str, Rotation); 4] = [
    ("0", Rotation::Portrait),
    ("-1.5708", Rotation::Landscape),
    ("-3.14159", Rotation::ReversePortrait),
    ("1.5708", Rotation::ReverseLandscape),
  ];

  fn roll(text: &str) -> f64 {
    text.parse::<f64>().expect("captured roll parses")
  }

  #[test]
  fn the_measured_rotation_cycle_maps_back_to_its_rotations() {
    for (text, expected) in LIVE_ROLL_CYCLE {
      assert_eq!(rotation_from_roll(roll(text)), expected, "roll {text}");
    }
  }

  #[test]
  fn the_emulators_negative_zero_reads_as_portrait() {
    // `orientation = -0:0:-3.14159` really is what comes back; the leading
    // value is a signed zero.
    assert_eq!(rotation_from_roll(roll("-0")), Rotation::Portrait);
  }

  #[test]
  fn a_roll_off_a_right_angle_still_resolves() {
    // A device tilted by `sensor set` will not sit exactly on a right angle.
    let quarter = -FRAC_PI_2;
    assert_eq!(rotation_from_roll(quarter + 0.05), Rotation::Landscape);
    assert_eq!(rotation_from_roll(quarter - 0.05), Rotation::Landscape);
  }

  #[test]
  fn a_roll_beyond_one_turn_wraps() {
    assert_eq!(rotation_from_roll(-2.0 * PI), Rotation::Portrait);
    assert_eq!(
      rotation_from_roll(-2.0 * PI - FRAC_PI_2),
      Rotation::Landscape
    );
  }

  #[test]
  fn a_non_finite_roll_does_not_panic() {
    // `as i64` on a NaN is a saturating cast, not UB, but the result would be a
    // meaningless rotation; portrait is the honest fallback.
    assert_eq!(rotation_from_roll(f64::NAN), Rotation::Portrait);
    assert_eq!(rotation_from_roll(f64::INFINITY), Rotation::Portrait);
  }

  #[test]
  fn a_reading_with_three_values_yields_a_rotation_and_its_raw_roll() {
    let landscape = roll("-1.5708");
    let facing = rotation_from_reading(&reading(vec![0.0, 0.0, landscape])).expect("parsed");
    assert_eq!(facing.rotation, Rotation::Landscape);
    assert_eq!(facing.roll_radians, landscape);
    // The persistent form travels with the reading, so the UI never has to
    // recompute the portrait/landscape collapse.
    let state = RotationState::new(facing, Screen::Follows);
    assert_eq!(state.persistent_orientation, "landscape");
    assert_eq!(state.screen, Screen::Follows);
  }

  #[test]
  fn a_held_screen_travels_beside_the_sensor_rotation() {
    let facing = rotation_from_reading(&reading(vec![0.0, 0.0, roll("-1.5708")])).expect("parsed");
    let held = Screen::Held {
      shows: Rotation::Portrait,
      reason: HoldReason::AutoRotateOff,
    };
    let json = serde_json::to_value(RotationState::new(facing, held)).expect("serialize");
    assert_eq!(json["rotation"], "landscape");
    assert_eq!(json["screen"]["kind"], "held");
    assert_eq!(json["screen"]["shows"], "portrait");
    assert_eq!(json["screen"]["reason"], "autoRotateOff");
  }

  #[test]
  fn a_reading_without_a_roll_is_refused_rather_than_defaulted() {
    // Defaulting to portrait here would rotate a device the wrong number of
    // times and report success.
    let error = rotation_from_reading(&reading(vec![0.0, 0.0])).expect_err("should fail");
    assert!(error.contains("three"), "{error}");
  }

  #[test]
  fn planning_a_rotation_never_asks_for_more_than_three_turns() {
    for from in 0..4 {
      for to in 0..4 {
        let turns = plan_rotation(Rotation::from_index(from), Rotation::from_index(to));
        assert!(turns <= 3, "{from} -> {to} wanted {turns}");
      }
    }
  }

  #[test]
  fn planning_a_rotation_lands_on_the_target() {
    for from in 0..4 {
      for to in 0..4 {
        let start = Rotation::from_index(from);
        let target = Rotation::from_index(to);
        let mut at = start;
        for _ in 0..plan_rotation(start, target) {
          at = at.next_clockwise();
        }
        assert_eq!(at, target, "{start:?} -> {target:?}");
      }
    }
  }

  #[test]
  fn going_back_one_turn_costs_three_forward_turns() {
    // There is no counter-clockwise verb, so this is the only way round.
    assert_eq!(
      plan_rotation(Rotation::Landscape, Rotation::Portrait),
      3,
      "the emulator has no counter-clockwise rotate"
    );
  }

  #[test]
  fn a_rotation_already_in_place_costs_nothing() {
    for index in 0..4 {
      let at = Rotation::from_index(index);
      assert_eq!(plan_rotation(at, at), 0, "{at:?}");
    }
  }

  #[test]
  fn a_phone_reports_no_hinges_and_is_not_foldable() {
    // Exactly what a live Pixel_9a reports.
    let phone = vec![
      sensor("acceleration", true),
      sensor("hinge-angle0", false),
      sensor("hinge-angle1", false),
      sensor("hinge-angle2", false),
    ];
    assert!(hinge_sensors(&phone).is_empty());
    assert!(!is_foldable(&phone));
  }

  #[test]
  fn an_enabled_hinge_makes_a_device_foldable() {
    let fold = vec![sensor("acceleration", true), sensor("hinge-angle0", true)];
    assert_eq!(hinge_sensors(&fold), vec!["hinge-angle0".to_string()]);
    assert!(is_foldable(&fold));
  }

  #[test]
  fn a_multi_hinge_device_reports_every_enabled_hinge() {
    let two = vec![
      sensor("hinge-angle0", true),
      sensor("hinge-angle1", true),
      sensor("hinge-angle2", false),
    ];
    assert_eq!(hinge_sensors(&two).len(), 2);
  }

  #[test]
  fn a_sensor_merely_named_like_a_hinge_does_not_count() {
    assert!(hinge_sensors(&[sensor("hinge", true)]).is_empty());
  }

  #[test]
  fn the_five_supported_postures_match_the_emulators_usage_line() {
    // KO: Usage: "posture <posture_id>" 1: closed 2: half-opened 3: opened
    //     4: flipped 5: tent
    let options = supported_postures();
    assert_eq!(options.len(), 5);
    let ids: Vec<u8> = options.iter().map(|option| option.id).collect();
    assert_eq!(ids, vec![1, 2, 3, 4, 5]);
    assert_eq!(options[0].posture, Posture::Closed);
    assert_eq!(options[4].posture, Posture::Tent);
  }

  #[test]
  fn the_persistent_default_collapses_to_the_two_values_the_ini_allows() {
    // hardware-properties.ini: `enum = portrait, landscape`. The two reversed
    // rotations have no persistent form.
    assert_eq!(initial_orientation_value(Rotation::Portrait), "portrait");
    assert_eq!(
      initial_orientation_value(Rotation::ReversePortrait),
      "portrait"
    );
    assert_eq!(initial_orientation_value(Rotation::Landscape), "landscape");
    assert_eq!(
      initial_orientation_value(Rotation::ReverseLandscape),
      "landscape"
    );
  }

  #[test]
  fn a_rotation_round_trips_through_its_index() {
    for index in 0..4 {
      let rotation = Rotation::from_index(index);
      assert_eq!(i64::from(rotation.index()), index);
    }
  }

  #[test]
  fn four_clockwise_turns_return_to_the_start() {
    let mut at = Rotation::Portrait;
    for _ in 0..4 {
      at = at.next_clockwise();
    }
    assert_eq!(at, Rotation::Portrait);
  }

  #[test]
  fn a_swallowed_rotate_costs_one_extra_turn_not_a_wrong_landing() {
    // The measured hazard: after a `sensor set acceleration`, the next `rotate`
    // spends itself resynchronising the physical model and the screen does not
    // move. This models the console's side of that so the convergence budget
    // can be checked without a device.
    let mut at = Rotation::Portrait;
    let wanted = Rotation::ReversePortrait;
    let mut sent = 0u8;
    let mut swallow_next = true;
    while at != wanted && sent < 8 {
      sent += 1;
      if swallow_next {
        swallow_next = false;
        continue;
      }
      at = at.next_clockwise();
    }
    assert_eq!(at, wanted);
    // Two turns of travel, plus the one the emulator ate.
    assert_eq!(sent, plan_rotation(Rotation::Portrait, wanted) + 1);
    assert!(
      sent <= 8,
      "the convergence budget must cover a swallowed turn"
    );
  }

  #[test]
  fn a_rotation_serialises_as_the_camel_case_the_frontend_expects() {
    let json = serde_json::to_string(&Rotation::ReverseLandscape).expect("serialize");
    assert_eq!(json, "\"reverseLandscape\"");
  }
}
