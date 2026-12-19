//! The route model and the 1 Hz planner.
//!
//! # Why 1 Hz
//!
//! Android's GNSS HAL delivers a fix about once a second, and the emulator's
//! own `geo fix` path is a single discrete position with no interpolation
//! behind it. Sending faster buys nothing the guest can use; sending slower
//! makes a moving marker jump. So a route is resampled onto a one-second grid
//! of *route* time, and playback walks that grid.
//!
//! # The two clocks
//!
//! Keeping them apart is what makes the speed multiplier honest.
//!
//! - **Route time** is the timeline the plan is built on. One sample per
//!   second of it, always, whatever the multiplier.
//! - **Wall time** is how fast that grid is consumed: the tick interval is
//!   `1 s / multiplier`. At 4× the same samples go out every 250 ms, so the
//!   device sees four seconds of the journey per real second and every position
//!   it is given is one a vehicle actually occupied.
//!
//! The alternative — keeping a one-second tick and skipping samples — drops
//! positions, which is what makes a fast-forwarded route teleport through
//! corners. This does not.
//!
//! # Pure plan
//!
//! [`plan`] is a pure function from a [`Route`] and [`PlaybackOptions`] to a
//! `Vec<RouteSample>`, and it carries the geodesy. It is unit tested on its
//! own. Timing, state and delivery are in [`super::playback`].

use super::{
  Coordinate, GeoError, GeoErrorKind, distance_metres, initial_bearing_degrees, interpolate,
  mps_to_knots,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// The sampling grid, in seconds of route time. One second, because that is
/// what Android asks its GNSS HAL for.
pub const SAMPLE_INTERVAL_SECONDS: f64 = 1.0;

/// Most samples a plan may hold: 24 hours at 1 Hz.
///
/// A cap rather than a stream because the whole plan is materialised so that
/// seeking, looping and status are all O(1). 86 400 samples is about 5 MB,
/// which is a fine ceiling for a desktop app; past it the user gets a sentence
/// telling them how long their route actually is.
pub const MAX_SAMPLES: usize = 86_400;

/// Most points a route document may contribute.
pub const MAX_ROUTE_POINTS: usize = 200_000;

/// Ground speed used for a leg whose endpoints carry no usable timestamps:
/// 13.4 m/s, about 48 km/h or 30 mph — ordinary town driving.
pub const DEFAULT_SPEED_MPS: f64 = 13.4;

/// The range the wall-clock multiplier is held to.
///
/// The floor keeps a route from becoming indistinguishable from a paused one;
/// the ceiling keeps the console traffic at ten short lines a second, which one
/// emulator absorbs without the socket backing up.
pub const MIN_SPEED_MULTIPLIER: f64 = 0.1;
/// See [`MIN_SPEED_MULTIPLIER`].
pub const MAX_SPEED_MULTIPLIER: f64 = 10.0;

/// Two positions closer than this are treated as the same place: no bearing can
/// be read from the pair, and floating-point noise dominates.
const COINCIDENT_METRES: f64 = 0.5;

// ---------------------------------------------------------------------------
// The route
// ---------------------------------------------------------------------------

/// Which document a route was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RouteFormat {
  Gpx,
  Kml,
}

impl RouteFormat {
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Gpx => "GPX",
      Self::Kml => "KML",
    }
  }
}

/// One recorded point.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutePoint {
  pub latitude: f64,
  pub longitude: f64,
  /// Elevation in metres, when the document carried one.
  #[serde(default)]
  pub altitude: Option<f64>,
  /// The point's own timestamp, when the document carried one. This is what
  /// lets a route play back at the speed it was actually recorded at.
  #[serde(default)]
  pub timestamp: Option<DateTime<Utc>>,
}

impl RoutePoint {
  pub fn coordinate(&self) -> Coordinate {
    Coordinate {
      latitude: self.latitude,
      longitude: self.longitude,
      altitude: self.altitude,
    }
  }
}

/// A parsed route: an ordered list of points and where they came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Route {
  /// The document's own name, when it had one.
  #[serde(default)]
  pub name: Option<String>,
  /// The file it was read from. `None` for a route built in memory.
  #[serde(default)]
  pub source: Option<String>,
  pub format: RouteFormat,
  pub points: Vec<RoutePoint>,
  /// Things wrong with the document that did not stop it being read.
  ///
  /// The split is deliberate. A point whose latitude cannot be parsed is fatal,
  /// because dropping it would silently change the shape of the route. A point
  /// whose `<time>` cannot be parsed is a warning, because the route is still
  /// exactly the route — it just cannot be played at its recorded pace, and
  /// falls back to the assumed speed. Silently ignoring the second would leave
  /// a user watching a track play at 30 mph with no idea why.
  #[serde(default)]
  pub warnings: Vec<String>,
}

/// The bounding box of a route, for a map that wants to frame it.
///
/// Naive minima and maxima. A route that crosses the ±180° meridian therefore
/// reports a box spanning almost the whole planet — correct as an extent, wrong
/// as a frame. Callers that care must split such a route themselves; playback
/// does not care, because [`interpolate`] works on the great circle and never
/// consults this.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bounds {
  pub north: f64,
  pub south: f64,
  pub east: f64,
  pub west: f64,
}

impl Route {
  /// Reject a route that cannot be played, naming the reason.
  pub fn validate(&self) -> Result<(), GeoError> {
    if self.points.is_empty() {
      return Err(GeoError::new(
        GeoErrorKind::EmptyRoute,
        format!(
          "that {} document has no track points, route points or coordinates in it",
          self.format.as_str()
        ),
      ));
    }
    if self.points.len() > MAX_ROUTE_POINTS {
      return Err(GeoError::new(
        GeoErrorKind::RouteTooLong,
        format!(
          "that {} document holds {} points; the limit is {MAX_ROUTE_POINTS}",
          self.format.as_str(),
          self.points.len()
        ),
      ));
    }
    for (index, point) in self.points.iter().enumerate() {
      point.coordinate().validate().map_err(|error| {
        GeoError::new(
          error.kind,
          format!(
            "point {} of the route is unusable: {}",
            index + 1,
            error.message
          ),
        )
      })?;
    }
    Ok(())
  }

  /// The bounding box, or `None` for an empty route.
  pub fn bounds(&self) -> Option<Bounds> {
    let first = self.points.first()?;
    let mut bounds = Bounds {
      north: first.latitude,
      south: first.latitude,
      east: first.longitude,
      west: first.longitude,
    };
    for point in &self.points {
      bounds.north = bounds.north.max(point.latitude);
      bounds.south = bounds.south.min(point.latitude);
      bounds.east = bounds.east.max(point.longitude);
      bounds.west = bounds.west.min(point.longitude);
    }
    Some(bounds)
  }

  /// True when every point carries a timestamp and they never run backwards, so
  /// the document's own timing can be used instead of an assumed speed.
  pub fn is_timed(&self) -> bool {
    let mut previous: Option<DateTime<Utc>> = None;
    for point in &self.points {
      let Some(time) = point.timestamp else {
        return false;
      };
      if let Some(earlier) = previous
        && time < earlier
      {
        return false;
      }
      previous = Some(time);
    }
    !self.points.is_empty()
  }
}

// ---------------------------------------------------------------------------
// Planning
// ---------------------------------------------------------------------------

/// How a route should be played.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackOptions {
  /// Wall-clock multiplier. 1.0 is real time. See [`MIN_SPEED_MULTIPLIER`].
  pub speed_multiplier: f64,
  /// Start again from the first sample instead of finishing.
  pub looping: bool,
  /// Ground speed for legs with no usable timestamps, in metres per second.
  pub default_speed_mps: f64,
  /// Satellite count reported with every fix, 1–12.
  pub satellites: u8,
  /// Use the document's own timestamps when it has a complete, non-decreasing
  /// set. Turning this off replays a timed track at `default_speed_mps`, which
  /// is what you want for a track recorded on foot that you now want to drive.
  pub use_document_time: bool,
}

impl Default for PlaybackOptions {
  fn default() -> Self {
    Self {
      speed_multiplier: 1.0,
      looping: false,
      default_speed_mps: DEFAULT_SPEED_MPS,
      satellites: super::DEFAULT_SATELLITES,
      use_document_time: true,
    }
  }
}

impl PlaybackOptions {
  pub fn validate(&self) -> Result<(), GeoError> {
    if !self.speed_multiplier.is_finite()
      || !(MIN_SPEED_MULTIPLIER..=MAX_SPEED_MULTIPLIER).contains(&self.speed_multiplier)
    {
      return Err(GeoError::new(
        GeoErrorKind::InvalidOptions,
        format!(
          "the playback speed must be between {MIN_SPEED_MULTIPLIER}x and {MAX_SPEED_MULTIPLIER}x; {}x was asked for",
          self.speed_multiplier
        ),
      ));
    }
    if !self.default_speed_mps.is_finite() || !(0.1..=1000.0).contains(&self.default_speed_mps) {
      return Err(GeoError::new(
        GeoErrorKind::InvalidOptions,
        format!(
          "the assumed ground speed must be between 0.1 and 1000 metres per second; {} was asked for",
          self.default_speed_mps
        ),
      ));
    }
    if !(1..=12).contains(&self.satellites) {
      return Err(GeoError::new(
        GeoErrorKind::InvalidOptions,
        format!(
          "the emulator tracks 1 to 12 satellites; {} was asked for",
          self.satellites
        ),
      ));
    }
    Ok(())
  }
}

/// How long one sample lasts in wall time, at a given multiplier.
///
/// One function rather than one on [`PlaybackOptions`] and another on the live
/// control, because they must never be able to drift apart: the options set the
/// initial value and `set_speed` changes it afterwards, and both have to
/// produce the same interval for the same number.
pub fn tick_for(multiplier: f64) -> Duration {
  let multiplier = if multiplier.is_finite() {
    multiplier.clamp(MIN_SPEED_MULTIPLIER, MAX_SPEED_MULTIPLIER)
  } else {
    1.0
  };
  Duration::from_secs_f64(SAMPLE_INTERVAL_SECONDS / multiplier)
}

/// One position on the one-second grid.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteSample {
  /// Seconds of route time since the start.
  pub offset_seconds: f64,
  pub latitude: f64,
  pub longitude: f64,
  #[serde(default)]
  pub altitude: Option<f64>,
  /// Heading in degrees clockwise from true north.
  ///
  /// **Host-side only.** `geo fix` has no bearing argument, and a device given
  /// one of these fixes reports `bear=0.0`. This exists so a map marker can
  /// point the right way, and for nothing else.
  pub bearing_degrees: f64,
  pub speed_mps: f64,
  /// The same speed in knots, which is the unit `geo fix` takes.
  pub speed_knots: f64,
}

/// A planned route: the sample grid plus what it adds up to.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
  pub samples: Vec<RouteSample>,
  /// Route-time length in seconds.
  pub total_seconds: f64,
  /// Great-circle length in metres.
  pub distance_metres: f64,
  /// Whether the document's own timestamps drove the timing.
  pub timed: bool,
}

/// One leg between two consecutive points.
#[derive(Debug, Clone, Copy)]
struct Leg {
  from: Coordinate,
  to: Coordinate,
  distance: f64,
  duration: f64,
  /// Route time at `from`.
  start: f64,
  /// Initial bearing along the leg. Inherited from the previous leg when the
  /// two endpoints are effectively the same place, because a zero-length leg
  /// has no direction.
  bearing: f64,
}

/// Resample a route onto the one-second grid.
///
/// Pure: same route and options in, same samples out, no clock and no device.
///
/// Timing per leg, in order of preference:
///
/// 1. the two points' own timestamps, when [`PlaybackOptions::use_document_time`]
///    is set and the whole route is timed,
/// 2. `distance / default_speed_mps`.
///
/// A leg that would take zero time but covers ground (duplicate timestamps in a
/// recorded track — common, and a real GPX feature rather than a bug) falls
/// back to (2), because a sample grid cannot represent teleportation. A leg
/// that covers no ground but takes time is kept as a stop: the samples repeat
/// the position at zero speed, which is exactly what a parked car looks like.
pub fn plan(route: &Route, options: &PlaybackOptions) -> Result<Plan, GeoError> {
  route.validate()?;
  options.validate()?;

  let timed = options.use_document_time && route.is_timed();
  let points = &route.points;

  // A one-point route is a static pin, and is legal: exactly one sample.
  if points.len() == 1 {
    let point = points[0];
    return Ok(Plan {
      samples: vec![RouteSample {
        offset_seconds: 0.0,
        latitude: point.latitude,
        longitude: point.longitude,
        altitude: point.altitude,
        bearing_degrees: 0.0,
        speed_mps: 0.0,
        speed_knots: 0.0,
      }],
      total_seconds: 0.0,
      distance_metres: 0.0,
      timed,
    });
  }

  let legs = build_legs(points, options, timed);
  let distance_metres = legs.iter().map(|leg| leg.distance).sum();
  let total_seconds = legs.iter().map(|leg| leg.duration).sum::<f64>();

  // Every point coincident and no timestamps: nothing to play but the pin.
  if total_seconds <= 0.0 {
    let point = points[0];
    return Ok(Plan {
      samples: vec![RouteSample {
        offset_seconds: 0.0,
        latitude: point.latitude,
        longitude: point.longitude,
        altitude: point.altitude,
        bearing_degrees: legs.first().map_or(0.0, |leg| leg.bearing),
        speed_mps: 0.0,
        speed_knots: 0.0,
      }],
      total_seconds: 0.0,
      distance_metres,
      timed,
    });
  }

  let count = expected_sample_count(total_seconds);
  if count > MAX_SAMPLES {
    return Err(GeoError::new(
      GeoErrorKind::RouteTooLong,
      format!(
        "that route plays for {} at 1 fix a second, which is {count} fixes; the limit is {MAX_SAMPLES} ({} hours)",
        format_duration(total_seconds),
        MAX_SAMPLES / 3600
      ),
    ));
  }

  let mut samples = Vec::with_capacity(count);
  let mut cursor = 0usize;
  let mut offset = 0.0;
  while offset < total_seconds {
    cursor = advance_to(&legs, cursor, offset);
    samples.push(sample_at(&legs[cursor], offset));
    offset += SAMPLE_INTERVAL_SECONDS;
  }
  // The last point of a route always gets a sample of its own, even when the
  // route's length is not a whole number of seconds. Without this a 4.2 s route
  // would stop 200 ms short of its destination, which is exactly the sort of
  // "nearly right" that is hard to see and impossible to explain.
  let last = legs.len() - 1;
  samples.push(sample_at(&legs[last], total_seconds));

  Ok(Plan {
    samples,
    total_seconds,
    distance_metres,
    timed,
  })
}

/// The number of samples [`plan`] will produce for a route of this length.
/// Split out so the cap can be checked before anything is allocated.
fn expected_sample_count(total_seconds: f64) -> usize {
  // One per whole second strictly inside the route, plus the forced final one.
  let whole = (total_seconds / SAMPLE_INTERVAL_SECONDS).ceil();
  let whole = if whole.is_finite() && whole >= 0.0 {
    whole.min(MAX_SAMPLES as f64 + 1.0) as usize
  } else {
    0
  };
  whole + 1
}

fn build_legs(points: &[RoutePoint], options: &PlaybackOptions, timed: bool) -> Vec<Leg> {
  let mut legs = Vec::with_capacity(points.len().saturating_sub(1));
  let mut start = 0.0;
  let mut previous_bearing = 0.0;

  for pair in points.windows(2) {
    let from = pair[0];
    let to = pair[1];
    let distance = distance_metres(from.coordinate(), to.coordinate());

    let bearing = if distance > COINCIDENT_METRES {
      initial_bearing_degrees(from.coordinate(), to.coordinate())
    } else {
      previous_bearing
    };
    previous_bearing = bearing;

    let document_duration = if timed {
      match (from.timestamp, to.timestamp) {
        (Some(a), Some(b)) => {
          let seconds = (b - a).as_seconds_f64();
          if seconds > 0.0 { Some(seconds) } else { None }
        }
        _ => None,
      }
    } else {
      None
    };

    let duration = match document_duration {
      Some(seconds) => seconds,
      // No usable timestamp: fall back to the assumed speed. A leg that covers
      // no ground then takes no time, and drops out of the timeline.
      None => distance / options.default_speed_mps,
    };

    legs.push(Leg {
      from: from.coordinate(),
      to: to.coordinate(),
      distance,
      duration,
      start,
      bearing,
    });
    start += duration;
  }
  legs
}

/// Walk `cursor` forward to the leg containing `offset`.
///
/// Forward-only, because [`plan`] samples in increasing order; this makes the
/// whole sampling pass linear in the number of legs rather than quadratic.
fn advance_to(legs: &[Leg], mut cursor: usize, offset: f64) -> usize {
  while cursor + 1 < legs.len() && offset >= legs[cursor].start + legs[cursor].duration {
    cursor += 1;
  }
  cursor
}

fn sample_at(leg: &Leg, offset: f64) -> RouteSample {
  let fraction = if leg.duration > 0.0 {
    ((offset - leg.start) / leg.duration).clamp(0.0, 1.0)
  } else {
    // A zero-duration leg is entered and left in the same instant, so the only
    // meaningful position on it is its end.
    1.0
  };
  let position = interpolate(leg.from, leg.to, fraction);
  let speed_mps = if leg.duration > 0.0 {
    leg.distance / leg.duration
  } else {
    0.0
  };

  // Recomputed from where the marker actually is, not taken once for the whole
  // leg: on a great circle the heading changes continuously, and on a long leg
  // the difference is visible.
  let remaining = distance_metres(position, leg.to);
  let bearing_degrees = if remaining > COINCIDENT_METRES {
    initial_bearing_degrees(position, leg.to)
  } else {
    leg.bearing
  };

  RouteSample {
    offset_seconds: offset,
    latitude: position.latitude,
    longitude: position.longitude,
    altitude: position.altitude,
    bearing_degrees,
    speed_mps,
    speed_knots: mps_to_knots(speed_mps),
  }
}

/// `1h 04m 12s`, for an error message that has to be read by a person.
fn format_duration(seconds: f64) -> String {
  let total = seconds.max(0.0).round() as u64;
  let (hours, minutes, secs) = (total / 3600, (total % 3600) / 60, total % 60);
  if hours > 0 {
    format!("{hours}h {minutes:02}m {secs:02}s")
  } else if minutes > 0 {
    format!("{minutes}m {secs:02}s")
  } else {
    format!("{secs}s")
  }
}

/// Small routes for the tests here and in [`super::playback`].
#[cfg(test)]
pub(super) mod fixtures {
  use super::{Route, RouteFormat, RoutePoint};

  pub fn point(latitude: f64, longitude: f64) -> RoutePoint {
    RoutePoint {
      latitude,
      longitude,
      altitude: None,
      timestamp: None,
    }
  }

  pub fn route_of(points: Vec<RoutePoint>) -> Route {
    Route {
      name: Some("test".to_string()),
      source: None,
      format: RouteFormat::Gpx,
      points,
      warnings: Vec::new(),
    }
  }

  pub fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
      (actual - expected).abs() <= tolerance,
      "expected {expected} +/- {tolerance}, got {actual}"
    );
  }
}

#[cfg(test)]
mod tests {
  use super::fixtures::{close, point, route_of};
  use super::*;

  fn timed_point(latitude: f64, longitude: f64, seconds: i64) -> RoutePoint {
    RoutePoint {
      timestamp: Some(
        DateTime::from_timestamp(1_700_000_000 + seconds, 0).expect("in-range timestamp"),
      ),
      ..point(latitude, longitude)
    }
  }

  /// A leg one degree of latitude long: 111 195 m, due north.
  fn one_degree_north() -> Route {
    route_of(vec![point(0.0, 0.0), point(1.0, 0.0)])
  }

  // -- planning -------------------------------------------------------------

  #[test]
  fn a_single_point_route_plans_to_one_stationary_sample() {
    let plan = plan(
      &route_of(vec![point(51.5072, -0.1276)]),
      &PlaybackOptions::default(),
    )
    .expect("plan");
    assert_eq!(plan.samples.len(), 1);
    assert_eq!(plan.total_seconds, 0.0);
    assert_eq!(plan.samples[0].speed_mps, 0.0);
    close(plan.samples[0].latitude, 51.5072, 1e-9);
  }

  #[test]
  fn an_empty_route_is_refused_by_name() {
    let error = plan(&route_of(vec![]), &PlaybackOptions::default()).expect_err("empty");
    assert_eq!(error.kind, GeoErrorKind::EmptyRoute);
    assert!(error.message.contains("GPX"), "{}", error.message);
  }

  #[test]
  fn samples_land_one_second_apart_in_route_time() {
    let plan = plan(&one_degree_north(), &PlaybackOptions::default()).expect("plan");
    for pair in plan.samples.windows(2).take(plan.samples.len() - 2) {
      close(pair[1].offset_seconds - pair[0].offset_seconds, 1.0, 1e-9);
    }
  }

  #[test]
  fn the_plan_is_as_long_as_the_distance_over_the_assumed_speed() {
    let options = PlaybackOptions {
      default_speed_mps: 10.0,
      ..PlaybackOptions::default()
    };
    let plan = plan(&one_degree_north(), &options).expect("plan");
    close(plan.distance_metres, 111_195.08, 0.1);
    close(plan.total_seconds, 11_119.508, 0.01);
    // One sample per whole second strictly inside the route, plus the forced
    // final one at the exact end.
    assert_eq!(plan.samples.len(), 11_121);
  }

  #[test]
  fn the_last_sample_lands_exactly_on_the_last_point() {
    // 4.2 seconds at 10 m/s over a 42 m leg: the grid stops at 4.0, so without
    // the forced final sample the route would end 2 m short.
    let options = PlaybackOptions {
      default_speed_mps: 10.0,
      ..PlaybackOptions::default()
    };
    let route = route_of(vec![point(0.0, 0.0), point(0.000_377_71, 0.0)]);
    let plan = plan(&route, &options).expect("plan");
    let last = plan.samples.last().expect("samples");
    close(last.offset_seconds, plan.total_seconds, 1e-9);
    close(last.latitude, 0.000_377_71, 1e-9);
    let previous = plan.samples[plan.samples.len() - 2];
    assert!(
      previous.offset_seconds < plan.total_seconds,
      "the forced sample must be the only one at the very end"
    );
  }

  #[test]
  fn a_northbound_leg_reports_a_bearing_of_zero_and_the_right_speed() {
    let options = PlaybackOptions {
      default_speed_mps: 10.0,
      ..PlaybackOptions::default()
    };
    let plan = plan(&one_degree_north(), &options).expect("plan");
    for sample in plan.samples.iter().take(50) {
      close(sample.bearing_degrees, 0.0, 1e-6);
      close(sample.speed_mps, 10.0, 1e-9);
      close(sample.speed_knots, 19.438_444_924_4, 1e-6);
    }
  }

  #[test]
  fn an_eastbound_leg_reports_a_bearing_of_ninety() {
    let route = route_of(vec![point(0.0, 0.0), point(0.0, 1.0)]);
    let plan = plan(&route, &PlaybackOptions::default()).expect("plan");
    close(plan.samples[0].bearing_degrees, 90.0, 1e-6);
    close(
      plan.samples.last().expect("samples").bearing_degrees,
      90.0,
      1e-6,
    );
  }

  /// The bearing must track the great circle rather than being frozen at the
  /// leg's start. On the long north-easterly leg used for the geodesy tests the
  /// heading swings by several degrees end to end.
  #[test]
  fn the_bearing_is_recomputed_along_a_long_leg() {
    let route = route_of(vec![point(50.066_39, -5.714_72), point(58.643_89, -3.07)]);
    let plan = plan(&route, &PlaybackOptions::default()).expect("plan");
    let first = plan.samples[0].bearing_degrees;
    let near_end = plan.samples[plan.samples.len() - 2].bearing_degrees;
    close(first, 9.119_810_3, 1e-4);
    assert!(
      (near_end - first).abs() > 1.0,
      "the heading should have swung along the great circle: {first} then {near_end}"
    );
  }

  #[test]
  fn document_timestamps_set_the_pace_when_every_point_has_one() {
    let route = route_of(vec![
      timed_point(0.0, 0.0, 0),
      timed_point(1.0, 0.0, 100),
      timed_point(2.0, 0.0, 300),
    ]);
    assert!(route.is_timed());
    let plan = plan(&route, &PlaybackOptions::default()).expect("plan");
    assert!(plan.timed);
    close(plan.total_seconds, 300.0, 1e-9);
    // 111 195 m in 100 s, then the same distance in 200 s.
    close(plan.samples[10].speed_mps, 1111.95, 0.1);
    close(plan.samples[200].speed_mps, 555.98, 0.1);
  }

  #[test]
  fn turning_document_time_off_falls_back_to_the_assumed_speed() {
    let route = route_of(vec![timed_point(0.0, 0.0, 0), timed_point(1.0, 0.0, 100)]);
    let options = PlaybackOptions {
      use_document_time: false,
      default_speed_mps: 10.0,
      ..PlaybackOptions::default()
    };
    let plan = plan(&route, &options).expect("plan");
    assert!(!plan.timed);
    close(plan.total_seconds, 11_119.508, 0.01);
  }

  #[test]
  fn one_point_without_a_timestamp_disqualifies_the_whole_document() {
    let route = route_of(vec![
      timed_point(0.0, 0.0, 0),
      point(1.0, 0.0),
      timed_point(2.0, 0.0, 300),
    ]);
    assert!(!route.is_timed());
    assert!(
      !plan(&route, &PlaybackOptions::default())
        .expect("plan")
        .timed
    );
  }

  #[test]
  fn timestamps_that_run_backwards_disqualify_the_document() {
    let route = route_of(vec![
      timed_point(0.0, 0.0, 100),
      timed_point(1.0, 0.0, 50),
      timed_point(2.0, 0.0, 300),
    ]);
    assert!(!route.is_timed());
  }

  /// Duplicate timestamps are common in recorded tracks. The leg still covers
  /// ground, so it must take time: falling back to the assumed speed keeps the
  /// marker moving instead of teleporting it.
  #[test]
  fn a_zero_duration_leg_that_covers_ground_falls_back_to_the_assumed_speed() {
    let route = route_of(vec![
      timed_point(0.0, 0.0, 0),
      timed_point(1.0, 0.0, 0),
      timed_point(1.0, 1.0, 200),
    ]);
    let options = PlaybackOptions {
      default_speed_mps: 10.0,
      ..PlaybackOptions::default()
    };
    let plan = plan(&route, &options).expect("plan");
    // 11 119.5 s for the first leg at 10 m/s, then 200 s for the second.
    close(plan.total_seconds, 11_319.508, 0.01);
  }

  /// A parked car: no ground covered, but time passing. The samples repeat the
  /// position at zero speed rather than dropping out of the timeline.
  #[test]
  fn a_stationary_timed_leg_is_kept_as_a_stop() {
    let route = route_of(vec![
      timed_point(51.5, -0.12, 0),
      timed_point(51.5, -0.12, 30),
      timed_point(51.6, -0.12, 60),
    ]);
    let plan = plan(&route, &PlaybackOptions::default()).expect("plan");
    close(plan.total_seconds, 60.0, 1e-9);
    for sample in plan.samples.iter().take(30) {
      close(sample.speed_mps, 0.0, 1e-9);
      close(sample.latitude, 51.5, 1e-9);
    }
    assert!(plan.samples[45].speed_mps > 100.0);
  }

  #[test]
  fn a_route_of_coincident_points_plans_to_a_single_pin() {
    let route = route_of(vec![point(51.5, -0.12), point(51.5, -0.12)]);
    let plan = plan(&route, &PlaybackOptions::default()).expect("plan");
    assert_eq!(plan.samples.len(), 1);
    assert_eq!(plan.total_seconds, 0.0);
  }

  #[test]
  fn a_route_longer_than_the_sample_cap_is_refused_with_its_own_length() {
    // 0.05 m/s over a degree of latitude: about 25 days.
    let options = PlaybackOptions {
      default_speed_mps: 0.1,
      ..PlaybackOptions::default()
    };
    let error = plan(&one_degree_north(), &options).expect_err("too long");
    assert_eq!(error.kind, GeoErrorKind::RouteTooLong);
    assert!(error.message.contains('h'), "{}", error.message);
    assert!(error.message.contains("24 hours"), "{}", error.message);
  }

  #[test]
  fn a_route_with_an_impossible_coordinate_names_the_point() {
    let route = route_of(vec![point(0.0, 0.0), point(91.0, 0.0)]);
    let error = plan(&route, &PlaybackOptions::default()).expect_err("bad point");
    assert_eq!(error.kind, GeoErrorKind::InvalidCoordinate);
    assert!(error.message.contains("point 2"), "{}", error.message);
  }

  #[test]
  fn altitude_is_carried_and_blended_across_a_leg() {
    let route = route_of(vec![
      RoutePoint {
        altitude: Some(0.0),
        ..point(0.0, 0.0)
      },
      RoutePoint {
        altitude: Some(1000.0),
        ..point(0.1, 0.0)
      },
    ]);
    let options = PlaybackOptions {
      default_speed_mps: 100.0,
      ..PlaybackOptions::default()
    };
    let plan = plan(&route, &options).expect("plan");
    close(plan.samples[0].altitude.expect("altitude"), 0.0, 1e-6);
    close(
      plan
        .samples
        .last()
        .expect("samples")
        .altitude
        .expect("altitude"),
      1000.0,
      1e-6,
    );
    let middle = plan.samples[plan.samples.len() / 2];
    assert!(
      middle.altitude.expect("altitude") > 100.0 && middle.altitude.expect("altitude") < 900.0,
      "{:?}",
      middle.altitude
    );
  }

  #[test]
  fn bounds_cover_every_point() {
    let route = route_of(vec![point(1.0, 2.0), point(-3.0, 4.0), point(5.0, -6.0)]);
    let bounds = route.bounds().expect("bounds");
    assert_eq!(bounds.north, 5.0);
    assert_eq!(bounds.south, -3.0);
    assert_eq!(bounds.east, 4.0);
    assert_eq!(bounds.west, -6.0);
  }

  // -- options --------------------------------------------------------------

  #[test]
  fn the_speed_multiplier_is_held_inside_its_range() {
    for bad in [0.0, 0.05, 10.1, 1000.0, f64::NAN, f64::INFINITY] {
      let options = PlaybackOptions {
        speed_multiplier: bad,
        ..PlaybackOptions::default()
      };
      let error = options.validate().expect_err("out of range");
      assert_eq!(error.kind, GeoErrorKind::InvalidOptions);
      assert!(
        error.message.contains("playback speed"),
        "{}",
        error.message
      );
    }
    for good in [MIN_SPEED_MULTIPLIER, 1.0, MAX_SPEED_MULTIPLIER] {
      assert!(
        PlaybackOptions {
          speed_multiplier: good,
          ..PlaybackOptions::default()
        }
        .validate()
        .is_ok()
      );
    }
  }

  #[test]
  fn the_satellite_count_matches_the_emulators_own_range() {
    for bad in [0u8, 13, 255] {
      assert!(
        PlaybackOptions {
          satellites: bad,
          ..PlaybackOptions::default()
        }
        .validate()
        .is_err()
      );
    }
  }

  #[test]
  fn the_tick_is_one_second_divided_by_the_multiplier() {
    assert_eq!(tick_for(1.0), Duration::from_secs(1));
    assert_eq!(tick_for(4.0), Duration::from_millis(250));
    assert_eq!(tick_for(0.5), Duration::from_secs(2));
    // Out of range or not a number falls back to a real interval rather than
    // to zero, which would be a busy loop hammering the console.
    assert_eq!(tick_for(f64::NAN), Duration::from_secs(1));
    assert_eq!(tick_for(0.0), Duration::from_secs(10));
    assert_eq!(tick_for(1000.0), Duration::from_millis(100));
  }

  #[test]
  fn duration_formatting_reads_like_a_duration() {
    assert_eq!(format_duration(5.0), "5s");
    assert_eq!(format_duration(65.0), "1m 05s");
    assert_eq!(format_duration(3852.0), "1h 04m 12s");
  }

  #[test]
  fn playback_options_round_trip_through_the_wire_names() {
    let options = PlaybackOptions {
      speed_multiplier: 2.5,
      looping: true,
      default_speed_mps: 8.0,
      satellites: 7,
      use_document_time: false,
    };
    let json = serde_json::to_string(&options).expect("serialize");
    assert_eq!(
      json,
      "{\"speedMultiplier\":2.5,\"looping\":true,\"defaultSpeedMps\":8.0,\"satellites\":7,\"useDocumentTime\":false}"
    );
    let back: PlaybackOptions = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, options);
  }
}
