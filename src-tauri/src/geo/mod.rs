//! Places, and a route that moves.
//!
//! - this file: the coordinate type and the geodesy on a sphere (distance,
//!   bearing, interpolation),
//! - [`route`]: the route model and the planner with one sample a second,
//! - [`playback`]: the playback engine and the registry of loaded routes,
//! - [`schedule`]: when each sample of a playing route is due,
//! - [`preview`]: a short form of a route's path, for the map,
//! - [`gpx`]: the GPX and KML document parsers and the file loader,
//! - [`kmz`]: the KML document in a KMZ archive,
//! - [`places`]: saved places.
//!
//! Everything that computes is pure. A position reaches an app only through
//! the [`playback::FixSink`] of the caller.

pub mod gpx;
pub mod kmz;
pub mod places;
pub mod playback;
pub mod preview;
pub mod route;
pub mod schedule;

use serde::{Deserialize, Serialize};

/// Mean Earth radius in metres (IUGG R₁, the arithmetic mean of the WGS 84
/// ellipsoid's three semi-axes).
///
/// Spherical geodesy on this radius is accurate to about 0.3 % of distance,
/// which is far inside the noise of a simulated GPS trace and hundreds of times
/// cheaper than Vincenty. Nothing here is navigation.
pub const EARTH_RADIUS_METRES: f64 = 6_371_008.8;

/// Metres per second in one knot: 1852 m / 3600 s, exactly.
pub const KNOT_MPS: f64 = 1852.0 / 3600.0;

/// Satellites that a phone with a clear sky typically tracks.
pub const DEFAULT_SATELLITES: u8 = 9;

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
  /// No route has been loaded yet.
  NoRouteLoaded,
  /// The route is not in a state that allows what was asked.
  WrongState,
  /// Nothing took the position. `message` says why.
  Refused,
  /// The saved places file could not be written.
  Storage,
}

/// A geo failure: a kind to branch on and a sentence to show.
///
/// Every message names what was attempted.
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

// ---------------------------------------------------------------------------
// Coordinates
// ---------------------------------------------------------------------------

/// A point on the sphere. Degrees, WGS 84, altitude in metres.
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

  /// Reject what is no place on Earth.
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
pub fn mps_to_knots(mps: f64) -> f64 {
  mps / KNOT_MPS
}

// ---------------------------------------------------------------------------
// Fixes
// ---------------------------------------------------------------------------

/// One position to hand over.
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
        format!("a phone tracks 1 to 12 satellites; {count} was asked for"),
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
  fn fifteen_knots_in_metres_per_second() {
    close(15.0 * KNOT_MPS, 7.716_666_666, 1e-6);
    close(mps_to_knots(7.716_666_666), 15.0, 1e-6);
  }

  #[test]
  fn a_knot_is_one_nautical_mile_an_hour() {
    close(KNOT_MPS * 3600.0, 1852.0, 1e-9);
  }

  // -- coordinate validation ------------------------------------------------

  #[test]
  fn a_coordinate_that_is_no_place_is_refused_by_name() {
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

  #[test]
  fn a_fix_with_an_impossible_satellite_count_is_refused() {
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
  fn errors_serialise_with_a_kind_the_frontend_can_branch_on() {
    let json = serde_json::to_string(&GeoError::new(
      GeoErrorKind::NoRouteLoaded,
      "no route has been loaded for Pixel 8",
    ))
    .expect("serialize");
    assert!(json.contains("\"kind\":\"noRouteLoaded\""), "{json}");
  }
}
