//! GPS location and route playback.
//!
//! A static pin, and a recorded route played back at roughly the rate Android
//! samples GPS, with play/pause/stop, a wall-clock multiplier and looping.
//!
//! The layout:
//!
//! - this file — the coordinate type, the spherical geodesy (distance, initial
//!   bearing, interpolation), the unit conversions, and the last-known-fix
//!   store,
//! - [`route`] — the route model and the pure 1 Hz planner,
//! - [`playback`] — the playback engine and the registry of loaded routes,
//! - [`schedule`] — when each sample of a playing route is due,
//! - [`preview`] — a short form of a route's path, for the map,
//! - [`gpx`] — the GPX and KML document parsers and the file loader,
//! - [`kmz`] — the KML document in a KMZ archive,
//! - [`nmea`] — NMEA 0183 sentence generation and validation,
//! - [`places`] — saved places, for every device.
//!
//! Everything that computes is pure and unit tested. Everything that touches a
//! device goes through [`crate::console`], which is the only thing in this
//! crate allowed to talk to an emulator console.
//!
//! # `geo fix` takes LONGITUDE FIRST
//!
//! ```text
//! 'geo fix <longitude> <latitude> [<altitude> [<satellites> [<velocity>]]]'
//! ```
//!
//! That is the emulator's own usage string, and it is the opposite of the order
//! every mapping library in the world uses. Get it backwards and every
//! coordinate this feature ever sends is wrong, in a way that looks plausible
//! (London becomes a point in the Atlantic, not an error). The ordering is
//! asserted by [`fix_verb_puts_longitude_first`] and again in
//! `crate::console::verb`.
//!
//! [`fix_verb_puts_longitude_first`]: tests::fix_verb_puts_longitude_first
//!
//! # Verified end to end on a live device
//!
//! Against Android emulator **36.2.12.0** (`build_id 14214601`) running
//! `system-images;android-36;google_apis_playstore;arm64-v8a`, with Google Maps
//! holding a `HIGH_ACCURACY` request open so the GNSS provider was actually
//! started:
//!
//! ```text
//! $ adb -s emulator-5554 emu geo fix 139.7671 35.6812 20 9 15
//! OK
//! $ adb -s emulator-5554 shell dumpsys location
//!       last location=Location[gps 35.681198,139.767098 hAcc=5.0 alt=20.0
//!         vel=7.71666 bear=0.0 bAcc=30.0 ...]
//! ```
//!
//! Three facts fall out of that one round trip, and all three shape this
//! module:
//!
//! 1. **Longitude first is real.** `139.7671` went out in the first argument
//!    slot and came back as the *second* number in Android's `lat,lon`
//!    rendering. Proved again by the emulator's own range errors:
//!    `geo fix 999 0` answers `KO: invalid longitude value`, `geo fix 0 999`
//!    answers `KO: invalid latitude value`.
//! 2. **The velocity argument is knots.** `15` knots came back as
//!    `vel=7.71666` m/s. 15 × 0.514444 = 7.716666. Hence [`KNOT_MPS`].
//! 3. **`geo fix` cannot carry a bearing.** `bear=0.0`, always. The console has
//!    no argument for it. So the bearing this module computes is for the *host*
//!    — the progress event, so a map marker can point the right way — and it is
//!    documented as never reaching Android rather than quietly implied.
//!
//! # `geo nmea` is accepted and then dropped (measured, 36.2.12.0)
//!
//! The verb is real and the console answers `OK`, but on this build the
//! sentence does not reach the guest's location provider. Fourteen consecutive
//! well-formed `$GPGGA` + `$GPRMC` pairs at Sydney, each with a correct XOR
//! checksum and a current UTC timestamp, each answered `OK`, left
//! `dumpsys location` pinned at the Tokyo coordinate a single `geo fix` had put
//! there minutes earlier. The console also answers `OK` to a sentence with a
//! deliberately wrong checksum, to `$GPGSV` (a type its own help text says is
//! unsupported), and to a sentence with no `$GP` prefix at all — so the console
//! validates nothing.
//!
//! Corroborating evidence in the binary: `android/emu/gps/src/android/gps.cpp`
//! carries the pair of log strings `sending '%s'` and
//! `missing GPS channel, ignored`, and the emulator's own generated sentences
//! are built from format strings ending `,,,*47` and `,0.0,W*47` — a *hard
//! coded* checksum, which is only safe if nothing downstream checks it.
//!
//! Two consequences, both deliberate:
//!
//! - **Route playback sends `geo fix`, never NMEA.** A playback mode built on
//!   NMEA would return `OK` on every tick and move nothing; a feature that
//!   silently does nothing is worse than one that is absent.
//! - **`send_nmea` still exists**, because the verb is real and a different
//!   emulator build or a `-gps <device>` redirect may consume it, but the
//!   caller is told. `geo.nmea.notDelivered` in `geo.json` is that sentence,
//!   and the UI is expected to show it.
//!
//! # `-no-location-ui`
//!
//! Verified present in `emulator -help-all` on this SDK:
//!
//! ```text
//! -no-location-ui    Disable the location UI in the extended window.
//! ```
//!
//! The extended window's own Location tab holds a position and re-sends it,
//! which fights a route being played from here. `src-tauri/src/emulator.rs`
//! does not pass the flag today; adding it is reported as a follow-up rather
//! than done here, because that file belongs to another agent.
//!
//! `hw.gps=yes` is already in the AVD `config.ini` every device is created
//! with, so nothing extra is needed there.

pub mod gpx;
pub mod kmz;
pub mod nmea;
pub mod places;
pub mod playback;
pub mod preview;
pub mod route;
pub mod schedule;

use crate::console::Verb;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// Mean Earth radius in metres (IUGG R₁, the arithmetic mean of the WGS 84
/// ellipsoid's three semi-axes).
///
/// Spherical geodesy on this radius is accurate to about 0.3 % of distance,
/// which is far inside the noise of a simulated GPS trace and hundreds of times
/// cheaper than Vincenty. Nothing here is navigation.
pub const EARTH_RADIUS_METRES: f64 = 6_371_008.8;

/// Metres per second in one knot: 1852 m / 3600 s, exactly.
///
/// Confirmed on the wire, not looked up: `geo fix … 15` (knots) arrived in the
/// guest as `vel=7.71666` m/s.
pub const KNOT_MPS: f64 = 1852.0 / 3600.0;

/// Satellite count sent when a caller asks for altitude or speed without
/// naming one.
///
/// `geo fix` takes 1–12 (`KO: invalid number of satellites. Must be an integer
/// between 1 and 12`, verified live at both 0 and 13). Nine is what a phone
/// with a clear sky typically tracks.
pub const DEFAULT_SATELLITES: u8 = 9;

/// Altitude substituted when a caller asks for a satellite count or a speed but
/// gives no altitude.
///
/// The console's trailing arguments are positional, so a gap is simply not
/// representable; see [`fill_positional`].
pub const DEFAULT_ALTITUDE_METRES: f64 = 0.0;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// What went wrong, in a form the UI can branch on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GeoErrorKind {
  /// A latitude, longitude, altitude or speed was outside its range, or not a
  /// finite number.
  InvalidCoordinate,
  /// A playback option, a sample index or a place name was out of range.
  InvalidOptions,
  /// The route file could not be opened or read.
  UnreadableFile,
  /// The file is not GPX or KML, or is not well-formed XML.
  UnsupportedFormat,
  /// The document parsed but held no usable points.
  EmptyRoute,
  /// The route would play for longer than this module is willing to buffer.
  RouteTooLong,
  /// No route has been loaded for this device yet.
  NoRouteLoaded,
  /// The route is not in a state that allows what was asked.
  WrongState,
  /// The device is not running, or has no console port.
  DeviceUnreachable,
  /// The emulator console refused or never answered. `message` carries its own
  /// words when it had any.
  Console,
  /// A generated or supplied NMEA sentence was rejected before it was sent.
  InvalidSentence,
  /// The saved places file could not be written.
  Storage,
}

/// A geo failure: a kind to branch on and a sentence to show.
///
/// Every message names what was attempted and, where a device is involved,
/// which one. "failed" is not an error message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeoError {
  pub kind: GeoErrorKind,
  pub message: String,
}

impl GeoError {
  pub fn new(kind: GeoErrorKind, message: impl Into<String>) -> Self {
    Self {
      kind,
      message: message.into(),
    }
  }
}

impl std::fmt::Display for GeoError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::error::Error for GeoError {}

impl From<crate::console::ConsoleError> for GeoError {
  fn from(error: crate::console::ConsoleError) -> Self {
    Self::new(GeoErrorKind::Console, error.message)
  }
}

// ---------------------------------------------------------------------------
// Coordinates
// ---------------------------------------------------------------------------

/// A point on the sphere. Degrees, WGS 84, altitude in metres.
///
/// Field order here is latitude-then-longitude, matching every map API and
/// every human reading it. The *wire* order is the opposite, and that reversal
/// happens in exactly one place — [`fix_verb`] — so there is one line to get
/// right rather than one per call site.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Coordinate {
  pub latitude: f64,
  pub longitude: f64,
  #[serde(default)]
  pub altitude: Option<f64>,
}

impl Coordinate {
  pub fn new(latitude: f64, longitude: f64) -> Self {
    Self {
      latitude,
      longitude,
      altitude: None,
    }
  }

  /// Reject anything the emulator would reject, before it reaches the wire.
  ///
  /// The ranges are the console's own, quoted from its refusals:
  /// `KO: invalid longitude value. Should be in [-180,+180] range` and
  /// `KO: invalid latitude value. Should be in [-90,+90] range`.
  pub fn validate(&self) -> Result<(), GeoError> {
    if !self.latitude.is_finite() || !(-90.0..=90.0).contains(&self.latitude) {
      return Err(GeoError::new(
        GeoErrorKind::InvalidCoordinate,
        format!(
          "latitude {} is out of range; it must be between -90 and 90 degrees",
          self.latitude
        ),
      ));
    }
    if !self.longitude.is_finite() || !(-180.0..=180.0).contains(&self.longitude) {
      return Err(GeoError::new(
        GeoErrorKind::InvalidCoordinate,
        format!(
          "longitude {} is out of range; it must be between -180 and 180 degrees",
          self.longitude
        ),
      ));
    }
    if let Some(altitude) = self.altitude
      && !altitude.is_finite()
    {
      return Err(GeoError::new(
        GeoErrorKind::InvalidCoordinate,
        "altitude must be a finite number of metres".to_string(),
      ));
    }
    Ok(())
  }
}

// ---------------------------------------------------------------------------
// Spherical geodesy
// ---------------------------------------------------------------------------

/// Great-circle distance in metres, by the haversine formula.
///
/// ```text
/// a = sin²(Δφ/2) + cos φ₁ · cos φ₂ · sin²(Δλ/2)
/// d = 2R · atan2(√a, √(1−a))
/// ```
///
/// Haversine rather than the spherical law of cosines because the latter loses
/// all its precision at small separations, and a 1 Hz route is nothing *but*
/// small separations — ten metres a tick at walking pace.
pub fn distance_metres(from: Coordinate, to: Coordinate) -> f64 {
  let phi1 = from.latitude.to_radians();
  let phi2 = to.latitude.to_radians();
  let delta_phi = phi2 - phi1;
  let delta_lambda = (to.longitude - from.longitude).to_radians();

  let a =
    (delta_phi / 2.0).sin().powi(2) + phi1.cos() * phi2.cos() * (delta_lambda / 2.0).sin().powi(2);
  // `a` can drift a hair past 1 at antipodes; clamping keeps the sqrt real.
  let a = a.clamp(0.0, 1.0);
  2.0 * EARTH_RADIUS_METRES * a.sqrt().atan2((1.0 - a).sqrt())
}

/// Initial bearing (forward azimuth) in degrees clockwise from true north, in
/// `[0, 360)`.
///
/// ```text
/// θ = atan2( sin Δλ · cos φ₂ , cos φ₁ · sin φ₂ − sin φ₁ · cos φ₂ · cos Δλ )
/// ```
///
/// "Initial" matters: on a great circle the bearing changes continuously along
/// the path, so this is the heading at `from`, which is exactly what a vehicle
/// at `from` is pointing at. Taking the bearing of the whole leg once and
/// reusing it for every sample inside that leg would be wrong for a long leg;
/// [`route::plan`] recomputes it per sample for that reason.
pub fn initial_bearing_degrees(from: Coordinate, to: Coordinate) -> f64 {
  let phi1 = from.latitude.to_radians();
  let phi2 = to.latitude.to_radians();
  let delta_lambda = (to.longitude - from.longitude).to_radians();

  let y = delta_lambda.sin() * phi2.cos();
  let x = phi1.cos() * phi2.sin() - phi1.sin() * phi2.cos() * delta_lambda.cos();
  normalise_bearing(y.atan2(x).to_degrees())
}

/// Fold any angle in degrees into `[0, 360)`.
pub fn normalise_bearing(degrees: f64) -> f64 {
  if !degrees.is_finite() {
    return 0.0;
  }
  let wrapped = degrees % 360.0;
  if wrapped < 0.0 {
    wrapped + 360.0
  } else {
    wrapped
  }
}

/// The point a fraction `f` of the way along the great circle from `from` to
/// `to`, by spherical linear interpolation.
///
/// ```text
/// δ = d/R
/// A = sin((1−f)δ)/sin δ      B = sin(fδ)/sin δ
/// x = A cos φ₁ cos λ₁ + B cos φ₂ cos λ₂
/// y = A cos φ₁ sin λ₁ + B cos φ₂ sin λ₂
/// z = A sin φ₁        + B sin φ₂
/// ```
///
/// Straight linear interpolation of latitude and longitude is wrong twice over:
/// it does not follow the great circle, and it walks the wrong way round the
/// planet across the ±180° meridian. This does neither. Altitude *is*
/// interpolated linearly, which is correct — altitude is not an angle.
///
/// `f` is clamped to `[0, 1]`; a degenerate leg (the two points coincident, or
/// antipodal, so `sin δ` vanishes) returns `from` rather than dividing by zero.
pub fn interpolate(from: Coordinate, to: Coordinate, f: f64) -> Coordinate {
  let f = if f.is_finite() {
    f.clamp(0.0, 1.0)
  } else {
    0.0
  };
  let altitude = lerp_altitude(from.altitude, to.altitude, f);

  let delta = distance_metres(from, to) / EARTH_RADIUS_METRES;
  let sin_delta = delta.sin();
  if sin_delta.abs() < 1e-12 {
    return Coordinate { altitude, ..from };
  }

  let a = ((1.0 - f) * delta).sin() / sin_delta;
  let b = (f * delta).sin() / sin_delta;

  let (phi1, lambda1) = (from.latitude.to_radians(), from.longitude.to_radians());
  let (phi2, lambda2) = (to.latitude.to_radians(), to.longitude.to_radians());

  let x = a * phi1.cos() * lambda1.cos() + b * phi2.cos() * lambda2.cos();
  let y = a * phi1.cos() * lambda1.sin() + b * phi2.cos() * lambda2.sin();
  let z = a * phi1.sin() + b * phi2.sin();

  Coordinate {
    latitude: z.atan2(x.hypot(y)).to_degrees(),
    longitude: y.atan2(x).to_degrees(),
    altitude,
  }
}

/// Linear blend of two optional altitudes. One side missing means the other
/// side's value carries; both missing means none.
fn lerp_altitude(from: Option<f64>, to: Option<f64>, f: f64) -> Option<f64> {
  match (from, to) {
    (Some(a), Some(b)) => Some(a + (b - a) * f),
    (Some(a), None) => Some(a),
    (None, Some(b)) => Some(b),
    (None, None) => None,
  }
}

/// Metres per second to knots.
///
/// Only this direction exists, and deliberately: the planner works in metres
/// per second because distance over time is, and the console takes knots. The
/// inverse would be an unused function pretending to be an API.
pub fn mps_to_knots(mps: f64) -> f64 {
  mps / KNOT_MPS
}

// ---------------------------------------------------------------------------
// Fixes
// ---------------------------------------------------------------------------

/// One position to hand the device.
///
/// `speed_knots` is in knots because that is the unit `geo fix` takes — proved
/// on the wire, not assumed. Callers working in metres per second go through
/// [`mps_to_knots`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fix {
  pub latitude: f64,
  pub longitude: f64,
  #[serde(default)]
  pub altitude: Option<f64>,
  /// `number of satellites being tracked (1-12)`.
  #[serde(default)]
  pub satellites: Option<u8>,
  /// `optional velocity in knots`.
  #[serde(default)]
  pub speed_knots: Option<f64>,
}

impl Fix {
  pub fn coordinate(&self) -> Coordinate {
    Coordinate {
      latitude: self.latitude,
      longitude: self.longitude,
      altitude: self.altitude,
    }
  }

  pub fn validate(&self) -> Result<(), GeoError> {
    self.coordinate().validate()?;
    if let Some(count) = self.satellites
      && !(1..=12).contains(&count)
    {
      return Err(GeoError::new(
        GeoErrorKind::InvalidCoordinate,
        format!("the emulator tracks 1 to 12 satellites; {count} was asked for"),
      ));
    }
    if let Some(speed) = self.speed_knots
      && (!speed.is_finite() || speed < 0.0)
    {
      return Err(GeoError::new(
        GeoErrorKind::InvalidCoordinate,
        "speed must be a finite number of knots and cannot be negative".to_string(),
      ));
    }
    Ok(())
  }
}

/// Fill the console's positional gaps.
///
/// `geo fix`'s trailing arguments are positional: `<altitude> [<satellites>
/// [<velocity>]]`. There is no syntax for "no altitude but nine satellites", so
/// a caller who asks for a speed and nothing else has asked for something the
/// wire cannot say. Rather than drop the speed silently or refuse a reasonable
/// request, the missing earlier arguments are filled with
/// [`DEFAULT_ALTITUDE_METRES`] and [`DEFAULT_SATELLITES`] — and it is written
/// down here, and returned in the [`LastFix`] the UI reads back, so nobody has
/// to guess where a `0` altitude came from.
pub fn fill_positional(fix: &Fix) -> (Option<f64>, Option<u8>, Option<f64>) {
  let wants_satellites = fix.satellites.is_some() || fix.speed_knots.is_some();
  let wants_altitude = fix.altitude.is_some() || wants_satellites;

  let altitude = if wants_altitude {
    Some(fix.altitude.unwrap_or(DEFAULT_ALTITUDE_METRES))
  } else {
    None
  };
  let satellites = if wants_satellites {
    Some(fix.satellites.unwrap_or(DEFAULT_SATELLITES))
  } else {
    None
  };
  (altitude, satellites, fix.speed_knots)
}

/// Turn a fix into the console verb that sends it.
///
/// **This is the one place in the codebase where latitude and longitude change
/// order.** [`Fix`] is latitude-first because humans and maps are; the wire is
/// longitude-first because the emulator is. One line, one test, one place to be
/// wrong.
pub fn fix_verb(fix: &Fix) -> Verb {
  let (altitude, satellites, velocity) = fill_positional(fix);
  Verb::GeoFix {
    longitude: fix.longitude,
    latitude: fix.latitude,
    altitude,
    satellites,
    velocity,
  }
}

/// Where a remembered fix came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FixSource {
  /// A pin dropped by hand.
  Manual,
  /// A tick of a route being played.
  Route,
}

/// The last fix this application sent to a device.
///
/// # Why this is remembered rather than read back
///
/// There is no console verb that reads a device's position. The whole `geo`
/// command family on emulator 36.2.12.0 is:
///
/// ```text
/// $ adb -s emulator-5554 emu help geo
///    geo nmea             send a GPS NMEA sentence
///    geo fix              send a simple GPS fix
///    geo gnss             send a GNSS sentence
/// ```
///
/// Three writes and no read. `get_location` therefore answers with what *this
/// app* last sent, which is honest and useful, and is not the same thing as
/// what Android currently believes. It is `None` before the first fix of a
/// session, and it says so in the UI copy rather than showing `0, 0`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastFix {
  pub fix: Fix,
  /// The heading the host computed, in degrees. Never reaches Android —
  /// `geo fix` has no bearing argument and the guest always reports
  /// `bear=0.0`. Present so a map marker can point the right way.
  #[serde(default)]
  pub bearing_degrees: Option<f64>,
  pub source: FixSource,
  /// When it was sent, RFC 3339.
  pub sent_at: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Process-wide state
// ---------------------------------------------------------------------------

/// Everything this feature remembers between calls.
///
/// A global rather than Tauri managed state, for the same reason
/// [`crate::console::pool`] is one: the playback tasks own live timers keyed by
/// device, so there must be exactly one registry, and the device stop path in
/// `runtime::supervisor` has to be able to cancel a route from code that holds
/// no `AppHandle` to pull a `State` out of.
#[derive(Default)]
pub struct GeoState {
  last: Mutex<HashMap<String, LastFix>>,
  players: playback::Players,
}

impl GeoState {
  /// Record what was just sent.
  pub fn remember(&self, device_id: &str, last: LastFix) {
    let mut map = self.last.lock().unwrap_or_else(|e| e.into_inner());
    map.insert(device_id.to_string(), last);
  }

  /// The last fix sent to a device, if any.
  pub fn last_fix(&self, device_id: &str) -> Option<LastFix> {
    let map = self.last.lock().unwrap_or_else(|e| e.into_inner());
    map.get(device_id).cloned()
  }

  /// The route registry.
  pub fn players(&self) -> &playback::Players {
    &self.players
  }

  /// Drop everything held for a device: its route, its playback task and its
  /// last fix. For a device delete. A device stop only stops the playback
  /// (see [`crate::runtime::teardown`]), so the route and the pin are there at
  /// the next start.
  ///
  /// Returns whether a route was loaded.
  pub fn forget(&self, device_id: &str) -> bool {
    let had_route = self.players.forget(device_id);
    let mut map = self.last.lock().unwrap_or_else(|e| e.into_inner());
    map.remove(device_id);
    had_route
  }

  /// Cancel every route and drop every remembered fix, for the exit path.
  ///
  /// Not a loop over the device catalog: at exit the authority on what is
  /// playing is this registry, and a route whose device record was already
  /// cleared by a crash or a reconcile is exactly the one a catalog loop would
  /// miss.
  pub fn forget_all(&self) -> usize {
    let stopped = self.players.forget_all();
    let mut map = self.last.lock().unwrap_or_else(|e| e.into_inner());
    map.clear();
    stopped
  }
}

/// The process-wide geo state.
pub fn state() -> &'static GeoState {
  static STATE: OnceLock<GeoState> = OnceLock::new();
  STATE.get_or_init(GeoState::default)
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Reference values computed against the worked examples published with the
  /// haversine and initial-bearing formulae (Chris Veness, *Movable Type
  /// Scripts*), recomputed at [`EARTH_RADIUS_METRES`]:
  ///
  /// - p₁ = 50°03′59″N 005°42′53″W, p₂ = 58°38′38″N 003°04′12″W
  /// - published distance 968.9 km, published initial bearing 009°07′11″
  const P1: Coordinate = Coordinate {
    latitude: 50.066_39,
    longitude: -5.714_72,
    altitude: None,
  };
  const P2: Coordinate = Coordinate {
    latitude: 58.643_89,
    longitude: -3.070_00,
    altitude: None,
  };

  fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
      (actual - expected).abs() <= tolerance,
      "expected {expected} +/- {tolerance}, got {actual}"
    );
  }

  /// A bare fix at a coordinate. Lives here rather than on [`Fix`] because
  /// nothing outside the tests needs it, and an unused constructor in the API
  /// is a promise nobody kept.
  fn fix_at(coordinate: Coordinate) -> Fix {
    Fix {
      latitude: coordinate.latitude,
      longitude: coordinate.longitude,
      altitude: coordinate.altitude,
      satellites: None,
      speed_knots: None,
    }
  }

  // -- geodesy --------------------------------------------------------------

  #[test]
  fn distance_matches_the_published_worked_example() {
    // 968.9 km published to four significant figures; a metre of tolerance
    // pins the implementation, not the reference.
    close(distance_metres(P1, P2), 968_854.858_987_7, 1.0);
  }

  #[test]
  fn bearing_matches_the_published_worked_example() {
    // 009°07′11″ = 9.11972°.
    close(initial_bearing_degrees(P1, P2), 9.119_810_333_566_99, 1e-6);
  }

  #[test]
  fn one_degree_along_the_equator_is_one_degree_of_the_great_circle() {
    let expected = EARTH_RADIUS_METRES * std::f64::consts::PI / 180.0;
    close(
      distance_metres(Coordinate::new(0.0, 0.0), Coordinate::new(0.0, 1.0)),
      expected,
      1e-6,
    );
    close(
      distance_metres(Coordinate::new(0.0, 0.0), Coordinate::new(1.0, 0.0)),
      expected,
      1e-6,
    );
  }

  #[test]
  fn the_four_cardinal_bearings_come_out_exact() {
    let origin = Coordinate::new(0.0, 0.0);
    close(
      initial_bearing_degrees(origin, Coordinate::new(1.0, 0.0)),
      0.0,
      1e-9,
    );
    close(
      initial_bearing_degrees(origin, Coordinate::new(0.0, 1.0)),
      90.0,
      1e-9,
    );
    close(
      initial_bearing_degrees(origin, Coordinate::new(-1.0, 0.0)),
      180.0,
      1e-9,
    );
    close(
      initial_bearing_degrees(origin, Coordinate::new(0.0, -1.0)),
      270.0,
      1e-9,
    );
  }

  #[test]
  fn a_bearing_is_never_negative() {
    // The raw atan2 answers -90 for due west; the caller must never see it.
    let west = initial_bearing_degrees(Coordinate::new(0.0, 0.0), Coordinate::new(0.0, -1.0));
    assert!((0.0..360.0).contains(&west), "{west}");
    assert_eq!(normalise_bearing(-90.0), 270.0);
    assert_eq!(normalise_bearing(450.0), 90.0);
    assert_eq!(normalise_bearing(360.0), 0.0);
    assert_eq!(normalise_bearing(f64::NAN), 0.0);
  }

  #[test]
  fn distance_is_zero_for_a_point_against_itself() {
    assert_eq!(distance_metres(P1, P1), 0.0);
  }

  #[test]
  fn interpolation_matches_the_published_midpoint() {
    let mid = interpolate(P1, P2, 0.5);
    // Published midpoint 54°21′44″N 004°31′50″W = 54.36228, -4.53067.
    close(mid.latitude, 54.362_287_926_573_14, 1e-6);
    close(mid.longitude, -4.530_671_305_398_09, 1e-6);
  }

  #[test]
  fn interpolation_hits_both_endpoints_exactly() {
    let start = interpolate(P1, P2, 0.0);
    close(start.latitude, P1.latitude, 1e-9);
    close(start.longitude, P1.longitude, 1e-9);
    let end = interpolate(P1, P2, 1.0);
    close(end.latitude, P2.latitude, 1e-9);
    close(end.longitude, P2.longitude, 1e-9);
  }

  /// Linear interpolation of the raw numbers would send the marker the long way
  /// round the planet — from 179.9°E to 179.9°W across every meridian on Earth
  /// instead of the 22 km actually between them. Great-circle interpolation
  /// crosses the date line.
  #[test]
  fn interpolation_crosses_the_antimeridian_the_short_way() {
    let west = Coordinate::new(0.0, 179.9);
    let east = Coordinate::new(0.0, -179.9);
    let mid = interpolate(west, east, 0.5);
    assert!(
      mid.longitude.abs() > 179.0,
      "the midpoint should sit on the date line, not at 0 degrees: {}",
      mid.longitude
    );
    close(mid.latitude, 0.0, 1e-9);
  }

  #[test]
  fn interpolating_a_degenerate_leg_returns_the_start_rather_than_a_nan() {
    let point = Coordinate::new(51.5, -0.12);
    let mid = interpolate(point, point, 0.5);
    assert!(mid.latitude.is_finite() && mid.longitude.is_finite());
    close(mid.latitude, 51.5, 1e-12);
  }

  #[test]
  fn interpolation_clamps_a_fraction_outside_zero_to_one() {
    let over = interpolate(P1, P2, 3.0);
    close(over.latitude, P2.latitude, 1e-9);
    let under = interpolate(P1, P2, -3.0);
    close(under.latitude, P1.latitude, 1e-9);
    let nan = interpolate(P1, P2, f64::NAN);
    close(nan.latitude, P1.latitude, 1e-9);
  }

  #[test]
  fn altitude_interpolates_linearly_and_survives_a_missing_side() {
    let low = Coordinate {
      altitude: Some(0.0),
      ..P1
    };
    let high = Coordinate {
      altitude: Some(100.0),
      ..P2
    };
    close(
      interpolate(low, high, 0.25).altitude.expect("altitude"),
      25.0,
      1e-9,
    );
    close(
      interpolate(low, P2, 0.5).altitude.expect("altitude"),
      0.0,
      1e-9,
    );
    close(
      interpolate(P1, high, 0.5).altitude.expect("altitude"),
      100.0,
      1e-9,
    );
    assert_eq!(interpolate(P1, P2, 0.5).altitude, None);
  }

  // -- units ----------------------------------------------------------------

  /// The guest reported `vel=7.71666` for a `geo fix … 15`. That is the
  /// constant, measured rather than looked up.
  #[test]
  fn fifteen_knots_is_the_speed_the_device_reported_back() {
    close(15.0 * KNOT_MPS, 7.716_666_666, 1e-6);
    close(mps_to_knots(7.716_666_666), 15.0, 1e-6);
  }

  #[test]
  fn a_knot_is_one_nautical_mile_an_hour() {
    close(KNOT_MPS * 3600.0, 1852.0, 1e-9);
  }

  // -- coordinate validation ------------------------------------------------

  #[test]
  fn a_coordinate_outside_the_emulators_ranges_is_refused_by_name() {
    let error = Coordinate::new(91.0, 0.0).validate().expect_err("latitude");
    assert_eq!(error.kind, GeoErrorKind::InvalidCoordinate);
    assert!(error.message.contains("latitude"), "{}", error.message);

    let error = Coordinate::new(0.0, 181.0)
      .validate()
      .expect_err("longitude");
    assert!(error.message.contains("longitude"), "{}", error.message);
  }

  #[test]
  fn the_range_limits_themselves_are_accepted() {
    assert!(Coordinate::new(90.0, 180.0).validate().is_ok());
    assert!(Coordinate::new(-90.0, -180.0).validate().is_ok());
  }

  #[test]
  fn a_non_finite_coordinate_is_refused() {
    assert!(Coordinate::new(f64::NAN, 0.0).validate().is_err());
    assert!(Coordinate::new(0.0, f64::INFINITY).validate().is_err());
    assert!(
      Coordinate {
        altitude: Some(f64::NAN),
        ..Coordinate::new(0.0, 0.0)
      }
      .validate()
      .is_err()
    );
  }

  // -- the wire order -------------------------------------------------------

  /// The test this whole module exists to make impossible to break.
  ///
  /// London is 51.5072°N, 0.1276°W. Rendered, that must be
  /// `geo fix -0.1276 51.5072` — longitude first. If this ever reads
  /// `geo fix 51.5072 -0.1276`, every device this app ever pins ends up in the
  /// Southern Ocean south of Australia.
  #[test]
  fn fix_verb_puts_longitude_first() {
    let verb = fix_verb(&Fix {
      latitude: 51.5072,
      longitude: -0.1276,
      altitude: None,
      satellites: None,
      speed_knots: None,
    });
    assert_eq!(verb.render(), "geo fix -0.1276 51.5072");
    assert!(verb.validate().is_ok());
  }

  #[test]
  fn fix_verb_renders_every_optional_argument_in_the_documented_order() {
    let verb = fix_verb(&Fix {
      latitude: 35.6812,
      longitude: 139.7671,
      altitude: Some(20.0),
      satellites: Some(9),
      speed_knots: Some(15.0),
    });
    // Byte for byte the line proved end to end against emulator 36.2.12.0,
    // which came back as `Location[gps 35.681198,139.767098 alt=20.0
    // vel=7.71666]`.
    assert_eq!(verb.render(), "geo fix 139.7671 35.6812 20 9 15");
  }

  #[test]
  fn a_speed_with_no_altitude_fills_the_positional_gap_rather_than_dropping_it() {
    let fix = Fix {
      latitude: 0.0,
      longitude: 0.0,
      altitude: None,
      satellites: None,
      speed_knots: Some(12.0),
    };
    let (altitude, satellites, velocity) = fill_positional(&fix);
    assert_eq!(altitude, Some(DEFAULT_ALTITUDE_METRES));
    assert_eq!(satellites, Some(DEFAULT_SATELLITES));
    assert_eq!(velocity, Some(12.0));
    // And the filled verb must survive the console's own gap check.
    let verb = fix_verb(&fix);
    assert!(verb.validate().is_ok(), "{:?}", verb.validate());
    assert_eq!(verb.render(), "geo fix 0 0 0 9 12");
  }

  #[test]
  fn a_bare_fix_sends_only_the_two_required_arguments() {
    let (altitude, satellites, velocity) = fill_positional(&fix_at(Coordinate::new(1.0, 2.0)));
    assert_eq!(altitude, None);
    assert_eq!(satellites, None);
    assert_eq!(velocity, None);
  }

  #[test]
  fn an_altitude_alone_does_not_invent_satellites() {
    let (altitude, satellites, velocity) = fill_positional(&Fix {
      altitude: Some(120.0),
      ..fix_at(Coordinate::new(1.0, 2.0))
    });
    assert_eq!(altitude, Some(120.0));
    assert_eq!(satellites, None);
    assert_eq!(velocity, None);
  }

  #[test]
  fn a_fix_outside_the_satellite_range_is_refused_with_the_emulators_own_limits() {
    let error = Fix {
      satellites: Some(13),
      ..fix_at(Coordinate::new(0.0, 0.0))
    }
    .validate()
    .expect_err("satellites");
    assert!(error.message.contains("1 to 12"), "{}", error.message);
    assert!(
      Fix {
        satellites: Some(0),
        ..fix_at(Coordinate::new(0.0, 0.0))
      }
      .validate()
      .is_err()
    );
  }

  #[test]
  fn a_negative_speed_is_refused() {
    assert!(
      Fix {
        speed_knots: Some(-1.0),
        ..fix_at(Coordinate::new(0.0, 0.0))
      }
      .validate()
      .is_err()
    );
  }

  // -- state ----------------------------------------------------------------

  #[test]
  fn the_last_fix_store_round_trips_and_forgets() {
    let state = GeoState::default();
    assert!(state.last_fix("dev-1").is_none());
    state.remember(
      "dev-1",
      LastFix {
        fix: fix_at(Coordinate::new(51.5, -0.12)),
        bearing_degrees: Some(90.0),
        source: FixSource::Manual,
        sent_at: Utc::now(),
      },
    );
    let stored = state.last_fix("dev-1").expect("stored");
    assert_eq!(stored.source, FixSource::Manual);
    close(stored.fix.latitude, 51.5, 1e-12);
    state.forget("dev-1");
    assert!(state.last_fix("dev-1").is_none());
  }

  #[test]
  fn errors_serialise_with_a_kind_the_frontend_can_branch_on() {
    let json = serde_json::to_string(&GeoError::new(
      GeoErrorKind::NoRouteLoaded,
      "no route has been loaded for Pixel 8",
    ))
    .expect("serialize");
    assert!(json.contains("\"kind\":\"noRouteLoaded\""), "{json}");
  }

  #[test]
  fn a_console_error_keeps_the_emulators_own_words() {
    let error: GeoError = crate::console::ConsoleError::new(
      crate::console::ConsoleErrorKind::Refused,
      "KO: invalid longitude value",
    )
    .into();
    assert_eq!(error.kind, GeoErrorKind::Console);
    assert!(error.message.contains("invalid longitude"));
  }
}
